package ingest_test

import (
	"bytes"
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"io"
	"log/slog"
	"net"
	"net/url"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/grpc/test/bufconn"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

func renewalEnv(t *testing.T) mtlsEnv {
	t.Helper()
	return startMTLSWith(t, func(authority *ca.CA, _ *store.Store) []ingest.Option {
		return []ingest.Option{ingest.WithRenewalSigner(authority.IssueClientCertFromCSR)}
	})
}

func identityURI(identity string) *url.URL {
	return &url.URL{Scheme: "sqlaudit", Host: "agent", Path: "/" + identity}
}

func renewalCSRPEM(t *testing.T, cn string, uris ...*url.URL) []byte {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	der, err := x509.CreateCertificateRequest(rand.Reader, &x509.CertificateRequest{
		Subject: pkix.Name{CommonName: cn},
		URIs:    uris,
	}, key)
	if err != nil {
		t.Fatal(err)
	}
	return pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE REQUEST", Bytes: der})
}

func validRenewalCSR(t *testing.T, identity string) []byte {
	t.Helper()
	return renewalCSRPEM(t, identity, identityURI(identity))
}

func parseCertPEM(t *testing.T, certPEM []byte) *x509.Certificate {
	t.Helper()
	block, _ := pem.Decode(certPEM)
	if block == nil || block.Type != "CERTIFICATE" {
		t.Fatal("no certificate PEM block")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		t.Fatal(err)
	}
	return cert
}

// backdatedRecorder records the initial certificate as issued in the past so
// it does not count against the 24h renewal rate limit.
type backdatedRecorder struct {
	st       *store.Store
	issuedAt time.Time
}

func (r backdatedRecorder) RecordCertificate(ctx context.Context, c store.IssuedCert) error {
	c.IssuedAt = r.issuedAt
	return r.st.RecordCertificate(ctx, c)
}

func startInsecureRenewal(t *testing.T) (pb.AuditServiceClient, *store.Store) {
	t.Helper()
	authority, _ := newCA(t)
	st, err := store.Open(filepath.Join(t.TempDir(), "insecure.db"))
	if err != nil {
		t.Fatal(err)
	}
	lis := bufconn.Listen(1 << 20)
	srv := grpc.NewServer()
	pb.RegisterAuditServiceServer(srv, ingest.NewServer(st, slog.New(slog.NewTextHandler(io.Discard, nil)), func() time.Time { return now },
		ingest.AllowInsecure(), ingest.WithRenewalSigner(authority.IssueClientCertFromCSR)))
	go func() { _ = srv.Serve(lis) }()
	conn, err := grpc.NewClient("passthrough:///bufnet",
		grpc.WithContextDialer(func(context.Context, string) (net.Conn, error) { return lis.Dial() }),
		grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close(); srv.Stop(); _ = st.Close() })
	return pb.NewAuditServiceClient(conn), st
}

func TestRenewCertificateValid(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := renewalEnv(t)
	seedInstance(t, env, "inst1")
	oldCertPEM, oldKeyPEM, err := env.ca.IssueClientCert(ctx,
		backdatedRecorder{st: env.st, issuedAt: time.Now().Add(-60 * 24 * time.Hour)}, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	oldCert := parseCertPEM(t, oldCertPEM)
	c := env.dial(t, env.ca.CertPEM(), oldCertPEM, oldKeyPEM)

	before := time.Now()
	resp, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "inst1")})
	if err != nil {
		t.Fatalf("renew certificate: %v", err)
	}
	certPEM, chainPEM := resp.GetCertificatePem(), resp.GetChainPem()
	if len(certPEM) == 0 || len(chainPEM) == 0 {
		t.Fatalf("empty renewal response: cert=%d chain=%d", len(certPEM), len(chainPEM))
	}
	for name, data := range map[string][]byte{"certificate": certPEM, "chain": chainPEM} {
		if bytes.Contains(data, []byte("PRIVATE KEY")) {
			t.Fatalf("%s response contains private key material", name)
		}
	}
	cert := parseCertPEM(t, certPEM)
	if cert.Subject.CommonName != "inst1" {
		t.Fatalf("certificate CN = %q, want inst1", cert.Subject.CommonName)
	}
	if id, err := ca.ClientIdentity(cert); err != nil || id != "inst1" {
		t.Fatalf("certificate identity = %q, %v, want inst1", id, err)
	}
	if len(cert.ExtKeyUsage) != 1 || cert.ExtKeyUsage[0] != x509.ExtKeyUsageClientAuth {
		t.Fatalf("extended key usage = %v, want clientAuth only", cert.ExtKeyUsage)
	}
	if cert.NotAfter.Before(before.Add(90*24*time.Hour-time.Minute)) || cert.NotAfter.After(time.Now().Add(90*24*time.Hour+time.Minute)) {
		t.Fatalf("NotAfter = %s, want about 90 days from issuance", cert.NotAfter)
	}
	if resp.GetNotAfterUnix() != cert.NotAfter.UTC().Unix() {
		t.Fatalf("not_after_unix = %d, want %d", resp.GetNotAfterUnix(), cert.NotAfter.UTC().Unix())
	}
	roots := x509.NewCertPool()
	if !roots.AppendCertsFromPEM(chainPEM) {
		t.Fatal("returned chain is not a CA PEM")
	}
	if _, err := cert.Verify(x509.VerifyOptions{Roots: roots, KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth}}); err != nil {
		t.Fatalf("issued certificate does not verify against returned chain: %v", err)
	}

	certs, err := env.st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(certs) != 2 {
		t.Fatalf("registered certificates = %d, want 2 (initial and renewed)", len(certs))
	}
	bySerial := map[string]store.IssuedCert{}
	for _, ic := range certs {
		bySerial[ic.Serial] = ic
	}
	newSerial, oldSerial := ca.SerialHex(cert), ca.SerialHex(oldCert)
	newEntry, ok := bySerial[newSerial]
	if !ok {
		t.Fatalf("renewed serial %s not recorded in issued_certificates", newSerial)
	}
	if newEntry.Kind != store.CertKindClient || newEntry.Identity != "inst1" ||
		!newEntry.NotAfter.Equal(cert.NotAfter) || !newEntry.RevokedAt.IsZero() {
		t.Fatalf("renewed registry entry = %+v", newEntry)
	}
	oldEntry, ok := bySerial[oldSerial]
	if !ok {
		t.Fatalf("old serial %s missing from issued_certificates", oldSerial)
	}
	if !oldEntry.RevokedAt.IsZero() {
		t.Fatalf("old certificate was revoked by renewal: %+v", oldEntry)
	}

	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"}); err != nil {
		t.Fatalf("old certificate rejected after renewal: %v", err)
	}
	oldStatus, err := env.st.CertificateStatus(ctx, oldSerial, "inst1")
	if err != nil || !oldStatus.Known || oldStatus.Revoked || oldStatus.IdentityRevoked {
		t.Fatalf("old certificate status = %+v, %v, want known active", oldStatus, err)
	}
}

func TestRenewCertificateRejectsCSRMismatch(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := renewalEnv(t)
	seedInstance(t, env, "inst1")
	oldCertPEM, oldKeyPEM, err := env.ca.IssueClientCert(ctx,
		backdatedRecorder{st: env.st, issuedAt: time.Now().Add(-60 * 24 * time.Hour)}, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	oldCert := parseCertPEM(t, oldCertPEM)
	c := env.dial(t, env.ca.CertPEM(), oldCertPEM, oldKeyPEM)

	resp, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{
		CsrPem: renewalCSRPEM(t, "victim", identityURI("victim")),
	})
	if status.Code(err) != codes.InvalidArgument {
		t.Fatalf("CSR CN mismatch: code %v (%v), want InvalidArgument", status.Code(err), err)
	}
	if resp != nil {
		t.Fatalf("rejected CSR returned a response: %+v", resp)
	}
	certs, err := env.st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(certs) != 1 || certs[0].Serial != ca.SerialHex(oldCert) {
		t.Fatalf("certificates after rejected CSR = %+v, want only the initial certificate", certs)
	}
}

func TestRenewCertificateRejectsRevokedSerial(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := renewalEnv(t)
	seedInstance(t, env, "inst1")
	oldCertPEM, oldKeyPEM, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	oldCert := parseCertPEM(t, oldCertPEM)
	c := env.dial(t, env.ca.CertPEM(), oldCertPEM, oldKeyPEM)
	if err := env.st.RevokeInstance(ctx, "inst1", "stolen", time.Now()); err != nil {
		t.Fatal(err)
	}

	resp, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "inst1")})
	if status.Code(err) != codes.PermissionDenied {
		t.Fatalf("revoked serial renewal: code %v (%v), want PermissionDenied", status.Code(err), err)
	}
	if resp != nil {
		t.Fatalf("revoked serial returned a response: %+v", resp)
	}
	certs, err := env.st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(certs) != 1 || certs[0].Serial != ca.SerialHex(oldCert) || certs[0].RevokedAt.IsZero() {
		t.Fatalf("certificates after revoked renewal = %+v, want only the revoked initial certificate", certs)
	}
}

func TestRenewCertificateRejectsLegacyRevokedIdentity(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := renewalEnv(t)
	seedInstance(t, env, "legacy")
	legacyCertPEM, legacyKeyPEM, err := env.ca.IssueClientCert(ctx, discardRecorder{}, "legacy")
	if err != nil {
		t.Fatal(err)
	}
	if err := env.st.RevokeInstance(ctx, "legacy", "decommissioned", time.Now()); err != nil {
		t.Fatal(err)
	}
	// Re-preparing clears instances.revoked_at but the legacy revocation stays sticky.
	freshCertPEM, freshKeyPEM, err := env.ca.IssueClientCert(ctx, env.st, "legacy")
	if err != nil {
		t.Fatal(err)
	}
	freshCert := parseCertPEM(t, freshCertPEM)
	if _, err := env.dial(t, env.ca.CertPEM(), freshCertPEM, freshKeyPEM).Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "legacy"}); err != nil {
		t.Fatalf("re-prepared certificate rejected: %v", err)
	}
	legacy := env.dial(t, env.ca.CertPEM(), legacyCertPEM, legacyKeyPEM)

	resp, err := legacy.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "legacy")})
	if status.Code(err) != codes.PermissionDenied {
		t.Fatalf("legacy-revoked identity renewal: code %v (%v), want PermissionDenied", status.Code(err), err)
	}
	if resp != nil {
		t.Fatalf("legacy-revoked identity returned a response: %+v", resp)
	}
	certs, err := env.st.ListCertificates(ctx, "legacy")
	if err != nil {
		t.Fatal(err)
	}
	if len(certs) != 1 || certs[0].Serial != ca.SerialHex(freshCert) {
		t.Fatalf("certificates after legacy-revoked renewal = %+v, want only the re-prepared certificate", certs)
	}
}

func TestRenewCertificateRateLimitsSecondRenewal(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := renewalEnv(t)
	seedInstance(t, env, "inst1")
	oldCertPEM, oldKeyPEM, err := env.ca.IssueClientCert(ctx,
		backdatedRecorder{st: env.st, issuedAt: time.Now().Add(-60 * 24 * time.Hour)}, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), oldCertPEM, oldKeyPEM)

	if _, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "inst1")}); err != nil {
		t.Fatalf("first renewal: %v", err)
	}
	before, err := env.st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(before) != 2 {
		t.Fatalf("registered certificates after first renewal = %d, want 2", len(before))
	}
	resp, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "inst1")})
	if status.Code(err) != codes.ResourceExhausted {
		t.Fatalf("second renewal within 24h: code %v (%v), want ResourceExhausted", status.Code(err), err)
	}
	if resp != nil {
		t.Fatalf("rate-limited renewal returned a response: %+v", resp)
	}
	if msg := strings.ToLower(status.Convert(err).Message()); !strings.Contains(msg, "retry later") {
		t.Fatalf("rate limit message = %q, want it to say retry later", msg)
	}
	after, err := env.st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(after) != len(before) {
		t.Fatalf("registered certificates after rate-limited renewal = %d, want %d", len(after), len(before))
	}
	for i := range before {
		if after[i].Serial != before[i].Serial {
			t.Fatalf("rate-limited renewal changed registry: before %+v after %+v", before, after)
		}
	}
}

func TestRenewCertificateUnconfiguredReturnsUnimplemented(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	oldCertPEM, oldKeyPEM, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	oldCert := parseCertPEM(t, oldCertPEM)
	c := env.dial(t, env.ca.CertPEM(), oldCertPEM, oldKeyPEM)

	resp, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "inst1")})
	if status.Code(err) != codes.Unimplemented {
		t.Fatalf("unconfigured signer: code %v (%v), want Unimplemented", status.Code(err), err)
	}
	if resp != nil {
		t.Fatalf("unconfigured signer returned a response: %+v", resp)
	}
	certs, err := env.st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(certs) != 1 || certs[0].Serial != ca.SerialHex(oldCert) {
		t.Fatalf("certificates after unconfigured renewal = %+v, want only the initial certificate", certs)
	}
}

func TestRenewCertificateInsecureWithoutClientCertFailsClosed(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	c, st := startInsecureRenewal(t)
	if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "inst1", Name: "inst1", Engine: "sqlserver", Host: "h", Port: 1433}); err != nil {
		t.Fatal(err)
	}

	resp, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "inst1")})
	code := status.Code(err)
	if code != codes.Unauthenticated && code != codes.PermissionDenied {
		t.Fatalf("insecure renewal without client certificate: code %v (%v), want Unauthenticated or PermissionDenied", code, err)
	}
	if resp != nil {
		t.Fatalf("insecure renewal returned a response: %+v", resp)
	}
	certs, err := st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(certs) != 0 {
		t.Fatalf("insecure renewal recorded certificates: %+v", certs)
	}
}

func TestRenewCertificateRevocationDuringIssuanceIssuesNothing(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLSWith(t, func(authority *ca.CA, st *store.Store) []ingest.Option {
		issue := authority.IssueClientCertFromCSR
		signer := func(ctx context.Context, rec ca.Recorder, identity string, csrPEM []byte) (certPEM, chainPEM []byte, err error) {
			// Simulate a revocation racing between authentication and recording.
			if err := st.RevokeInstance(ctx, identity, "concurrent", time.Now()); err != nil {
				return nil, nil, err
			}
			return issue(ctx, rec, identity, csrPEM)
		}
		return []ingest.Option{ingest.WithRenewalSigner(signer)}
	})
	seedInstance(t, env, "inst1")
	oldCertPEM, oldKeyPEM, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	oldCert := parseCertPEM(t, oldCertPEM)
	c := env.dial(t, env.ca.CertPEM(), oldCertPEM, oldKeyPEM)

	resp, err := c.RenewCertificate(ctx, &pb.RenewCertificateRequest{CsrPem: validRenewalCSR(t, "inst1")})
	if status.Code(err) != codes.PermissionDenied {
		t.Fatalf("revocation during issuance: code %v (%v), want PermissionDenied", status.Code(err), err)
	}
	if resp != nil {
		t.Fatalf("revocation during issuance returned a response: %+v", resp)
	}
	certs, err := env.st.ListCertificates(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(certs) != 1 || certs[0].Serial != ca.SerialHex(oldCert) || certs[0].RevokedAt.IsZero() {
		t.Fatalf("certificates after revoked issuance = %+v, want only the revoked initial certificate", certs)
	}
	inst, err := env.st.GetInstance(ctx, "inst1")
	if err != nil || inst.RevokedAt.IsZero() {
		t.Fatalf("instance after revoked issuance = %+v err %v, want still revoked", inst, err)
	}
}
