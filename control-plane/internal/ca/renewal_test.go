package ca

import (
	"bytes"
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/rsa"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/asn1"
	"encoding/pem"
	"errors"
	"net/url"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestLeafLifetimes(t *testing.T) {
	now := time.Date(2026, 12, 17, 12, 0, 0, 0, time.UTC)
	c := newCA(t)
	c.now = func() time.Time { return now }
	ctx := context.Background()

	t.Run("client leaf is 90 days with 5 minute backdate", func(t *testing.T) {
		certPEM, keyPEM, err := c.IssueClientCert(ctx, &memRec{}, "agent-01")
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Contains(keyPEM, []byte("PRIVATE KEY")) {
			t.Fatal("key-generating client path must still return a private key")
		}
		cert := parse(t, certPEM)
		if !cert.NotBefore.Equal(now.Add(-5 * time.Minute)) {
			t.Fatalf("client NotBefore = %s, want %s", cert.NotBefore, now.Add(-5*time.Minute))
		}
		wantNotAfter := now.Add(90 * 24 * time.Hour)
		if !cert.NotAfter.Equal(wantNotAfter) {
			t.Fatalf("client NotAfter = %s (lifetime %s), want %s (90d)", cert.NotAfter, cert.NotAfter.Sub(now), wantNotAfter)
		}
	})

	t.Run("server leaf stays one calendar year with 5 minute backdate", func(t *testing.T) {
		certPEM, _, err := c.IssueServerCert(ctx, &memRec{}, []string{"localhost"})
		if err != nil {
			t.Fatal(err)
		}
		cert := parse(t, certPEM)
		if !cert.NotBefore.Equal(now.Add(-5 * time.Minute)) {
			t.Fatalf("server NotBefore = %s, want %s", cert.NotBefore, now.Add(-5*time.Minute))
		}
		wantNotAfter := now.AddDate(1, 0, 0)
		if !cert.NotAfter.Equal(wantNotAfter) {
			t.Fatalf("server NotAfter = %s (lifetime %s), want %s (1 year)", cert.NotAfter, cert.NotAfter.Sub(now), wantNotAfter)
		}
	})
}

func p256Key(t *testing.T) *ecdsa.PrivateKey {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return key
}

func testCSRPEM(t *testing.T, key any, tmpl *x509.CertificateRequest) []byte {
	t.Helper()
	der, err := x509.CreateCertificateRequest(rand.Reader, tmpl, key)
	if err != nil {
		t.Fatal(err)
	}
	return pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE REQUEST", Bytes: der})
}

func parseTestCSR(t *testing.T, data []byte) *x509.CertificateRequest {
	t.Helper()
	block, _ := pem.Decode(data)
	if block == nil || block.Type != "CERTIFICATE REQUEST" {
		t.Fatal("no certificate request pem block")
	}
	csr, err := x509.ParseCertificateRequest(block.Bytes)
	if err != nil {
		t.Fatal(err)
	}
	return csr
}

func badSignatureCSRPEM(t *testing.T, key *ecdsa.PrivateKey, tmpl *x509.CertificateRequest) []byte {
	t.Helper()
	der, err := x509.CreateCertificateRequest(rand.Reader, tmpl, key)
	if err != nil {
		t.Fatal(err)
	}
	der[len(der)-1] ^= 0xff
	return pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE REQUEST", Bytes: der})
}

func basicConstraintsDER(t *testing.T, isCA bool) []byte {
	t.Helper()
	der, err := asn1.Marshal(struct {
		IsCA       bool `asn1:"optional"`
		MaxPathLen int  `asn1:"optional,default:-1"`
	}{IsCA: isCA, MaxPathLen: -1})
	if err != nil {
		t.Fatal(err)
	}
	return der
}

func extKeyUsageDER(t *testing.T, oids ...asn1.ObjectIdentifier) []byte {
	t.Helper()
	der, err := asn1.Marshal(oids)
	if err != nil {
		t.Fatal(err)
	}
	return der
}

func TestIssueClientCertFromCSR(t *testing.T) {
	now := time.Date(2026, 12, 17, 12, 0, 0, 0, time.UTC)
	c := newCA(t)
	c.now = func() time.Time { return now }
	key := p256Key(t)
	csr := testCSRPEM(t, key, &x509.CertificateRequest{
		Subject: pkix.Name{CommonName: "agent-01"},
		URIs:    []*url.URL{identityURL("agent-01")},
		ExtraExtensions: []pkix.Extension{{
			Id:    asn1.ObjectIdentifier{2, 5, 29, 37},
			Value: extKeyUsageDER(t, asn1.ObjectIdentifier{1, 3, 6, 1, 5, 5, 7, 3, 2}),
		}},
	})
	rec := &memRec{}
	certPEM, chainPEM, err := c.IssueClientCertFromCSR(context.Background(), rec, "agent-01", csr)
	if err != nil {
		t.Fatal(err)
	}
	for name, data := range map[string][]byte{"certificate": certPEM, "chain": chainPEM} {
		if bytes.Contains(data, []byte("PRIVATE KEY")) {
			t.Fatalf("%s result contains a private key", name)
		}
	}
	cert := parse(t, certPEM)
	csrParsed := parseTestCSR(t, csr)
	gotPub, ok := cert.PublicKey.(*ecdsa.PublicKey)
	if !ok {
		t.Fatalf("issued public key type %T, want ECDSA", cert.PublicKey)
	}
	wantPub, ok := csrParsed.PublicKey.(*ecdsa.PublicKey)
	if !ok {
		t.Fatalf("CSR public key type %T, want ECDSA", csrParsed.PublicKey)
	}
	if !gotPub.Equal(wantPub) {
		t.Fatal("issued public key does not match the CSR")
	}
	id, err := ClientIdentity(cert)
	if err != nil || id != "agent-01" {
		t.Fatalf("identity = %q, %v", id, err)
	}
	if cert.Subject.CommonName != "agent-01" {
		t.Fatalf("cn = %q", cert.Subject.CommonName)
	}
	if cert.IsCA {
		t.Fatal("issued client certificate must not be a CA")
	}
	if len(cert.ExtKeyUsage) != 1 || cert.ExtKeyUsage[0] != x509.ExtKeyUsageClientAuth || len(cert.UnknownExtKeyUsage) != 0 {
		t.Fatalf("extended key usage = %v / %v, want clientAuth only", cert.ExtKeyUsage, cert.UnknownExtKeyUsage)
	}
	if !cert.NotBefore.Equal(now.Add(-5 * time.Minute)) {
		t.Fatalf("NotBefore = %s, want %s", cert.NotBefore, now.Add(-5*time.Minute))
	}
	if !cert.NotAfter.Equal(now.Add(90 * 24 * time.Hour)) {
		t.Fatalf("NotAfter = %s, want 90 days after issuance", cert.NotAfter)
	}
	roots := x509.NewCertPool()
	if !roots.AppendCertsFromPEM(chainPEM) {
		t.Fatal("returned chain is not CA PEM")
	}
	if _, err := cert.Verify(x509.VerifyOptions{Roots: roots, KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth}}); err != nil {
		t.Fatalf("issued certificate does not chain to returned CA: %v", err)
	}
	if _, err := cert.Verify(x509.VerifyOptions{Roots: roots, KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth}}); err == nil {
		t.Fatal("client certificate verified for server auth")
	}
	if !bytes.Equal(chainPEM, c.CertPEM()) {
		t.Fatal("returned chain is not the CA certificate")
	}
	if len(rec.certs) != 1 {
		t.Fatalf("recorded %d certificates, want 1", len(rec.certs))
	}
	entry := rec.certs[0]
	if entry.Serial != SerialHex(cert) || entry.Kind != store.CertKindClient || entry.Identity != "agent-01" ||
		!entry.NotBefore.Equal(cert.NotBefore) || !entry.NotAfter.Equal(cert.NotAfter) || !entry.IssuedAt.Equal(now) {
		t.Fatalf("recorded %+v", entry)
	}
}

func TestIssueClientCertFromCSRRejectsInvalidRequests(t *testing.T) {
	ctx := context.Background()
	p256 := p256Key(t)
	rsaKey, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	p384, err := ecdsa.GenerateKey(elliptic.P384(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	c := newCA(t)
	for _, tc := range []struct {
		name     string
		identity string
		csr      []byte
	}{
		{
			name:     "rsa key",
			identity: "agent-01",
			csr:      testCSRPEM(t, rsaKey, &x509.CertificateRequest{Subject: pkix.Name{CommonName: "agent-01"}}),
		},
		{
			name:     "wrong curve",
			identity: "agent-01",
			csr:      testCSRPEM(t, p384, &x509.CertificateRequest{Subject: pkix.Name{CommonName: "agent-01"}}),
		},
		{
			name:     "CA basic constraints",
			identity: "agent-01",
			csr: testCSRPEM(t, p256, &x509.CertificateRequest{
				Subject: pkix.Name{CommonName: "agent-01"},
				ExtraExtensions: []pkix.Extension{{
					Id:    asn1.ObjectIdentifier{2, 5, 29, 19},
					Value: basicConstraintsDER(t, true),
				}},
			}),
		},
		{
			name:     "non-clientAuth EKU",
			identity: "agent-01",
			csr: testCSRPEM(t, p256, &x509.CertificateRequest{
				Subject: pkix.Name{CommonName: "agent-01"},
				ExtraExtensions: []pkix.Extension{{
					Id:    asn1.ObjectIdentifier{2, 5, 29, 37},
					Value: extKeyUsageDER(t, asn1.ObjectIdentifier{1, 3, 6, 1, 5, 5, 7, 3, 1}),
				}},
			}),
		},
		{
			name:     "unexpected extension",
			identity: "agent-01",
			csr: testCSRPEM(t, p256, &x509.CertificateRequest{
				Subject: pkix.Name{CommonName: "agent-01"},
				ExtraExtensions: []pkix.Extension{{
					Id:    asn1.ObjectIdentifier{1, 2, 3, 4, 5, 6},
					Value: []byte{0x05, 0x00},
				}},
			}),
		},
		{
			name:     "identity mismatch",
			identity: "agent-01",
			csr:      testCSRPEM(t, p256, &x509.CertificateRequest{Subject: pkix.Name{CommonName: "agent-02"}}),
		},
		{
			name:     "subject alternative name mismatch",
			identity: "agent-01",
			csr: testCSRPEM(t, p256, &x509.CertificateRequest{
				Subject: pkix.Name{CommonName: "agent-01"},
				URIs:    []*url.URL{identityURL("agent-02")},
			}),
		},
		{
			name:     "bad signature",
			identity: "agent-01",
			csr:      badSignatureCSRPEM(t, p256, &x509.CertificateRequest{Subject: pkix.Name{CommonName: "agent-01"}}),
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			rec := &memRec{}
			certPEM, chainPEM, err := c.IssueClientCertFromCSR(ctx, rec, tc.identity, tc.csr)
			if err == nil {
				t.Fatal("invalid CSR accepted")
			}
			if certPEM != nil || chainPEM != nil {
				t.Fatalf("rejected CSR returned material: cert=%v chain=%v", certPEM, chainPEM)
			}
			if len(rec.certs) != 0 {
				t.Fatalf("rejected CSR recorded %+v", rec.certs)
			}
		})
	}
}

func TestIssueClientCertFromCSRRequiresRecorder(t *testing.T) {
	c := newCA(t)
	key := p256Key(t)
	csr := testCSRPEM(t, key, &x509.CertificateRequest{Subject: pkix.Name{CommonName: "agent-01"}})
	ctx := context.Background()
	if cert, chain, err := c.IssueClientCertFromCSR(ctx, nil, "agent-01", csr); err == nil || cert != nil || chain != nil {
		t.Fatalf("nil recorder: cert %v chain %v err %v, want error and no material", cert, chain, err)
	}
	rec := &memRec{err: errors.New("disk full")}
	if cert, chain, err := c.IssueClientCertFromCSR(ctx, rec, "agent-01", csr); err == nil || cert != nil || chain != nil {
		t.Fatalf("failing recorder: cert %v chain %v err %v, want error and no material", cert, chain, err)
	}
	if len(rec.certs) != 0 {
		t.Fatalf("failing recorder kept %+v", rec.certs)
	}
}
