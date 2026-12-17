package ingest_test

import (
	"bytes"
	"context"
	"crypto/tls"
	"crypto/x509"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials"
	"google.golang.org/grpc/status"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

// newCA creates a CA in a fresh temp dir.
func newCA(t *testing.T) (*ca.CA, string) {
	t.Helper()
	dir := t.TempDir()
	authority, err := ca.LoadOrCreate(dir, make([]byte, 32))
	if err != nil {
		t.Fatal(err)
	}
	return authority, dir
}

type mtlsEnv struct {
	addr string
	ca   *ca.CA
	st   *store.Store
	logs *lockedBuf
}

// lockedBuf is a goroutine-safe log sink.
type lockedBuf struct {
	mu sync.Mutex
	b  bytes.Buffer
}

func (l *lockedBuf) Write(p []byte) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.b.Write(p)
}

func (l *lockedBuf) String() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.b.String()
}

// startMTLS runs a real localhost TLS listener on :0 secured by ServerTLS.
func startMTLS(t *testing.T) mtlsEnv {
	t.Helper()
	return startMTLSWith(t, nil)
}

// startMTLSWith is startMTLS with configure building the ingest server
// options once the CA and store exist.
func startMTLSWith(t *testing.T, configure func(*ca.CA, *store.Store) []ingest.Option) mtlsEnv {
	t.Helper()
	authority, dir := newCA(t)
	st, err := store.Open(filepath.Join(t.TempDir(), "m.db"))
	if err != nil {
		t.Fatal(err)
	}
	if err := authority.EnsureServerCert(context.Background(), st, dir, []string{"localhost", "127.0.0.1"}); err != nil {
		t.Fatal(err)
	}
	creds, err := ingest.ServerTLS(filepath.Join(dir, "server.crt"), filepath.Join(dir, "server.key"), filepath.Join(dir, "ca.crt"))
	if err != nil {
		t.Fatal(err)
	}
	logs := &lockedBuf{}
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	var opts []ingest.Option
	if configure != nil {
		opts = configure(authority, st)
	}
	srv := grpc.NewServer(grpc.Creds(creds))
	pb.RegisterAuditServiceServer(srv, ingest.NewServer(st, slog.New(slog.NewTextHandler(logs, nil)), func() time.Time { return now }, opts...))
	go func() { _ = srv.Serve(lis) }()
	t.Cleanup(func() { srv.Stop(); _ = st.Close() })
	return mtlsEnv{addr: lis.Addr().String(), ca: authority, st: st, logs: logs}
}

// dial connects with the given client certificate (nil = none) trusting rootPEM.
func (e mtlsEnv) dial(t *testing.T, rootPEM []byte, certPEM, keyPEM []byte) pb.AuditServiceClient {
	t.Helper()
	pool := x509.NewCertPool()
	if !pool.AppendCertsFromPEM(rootPEM) {
		t.Fatal("bad root PEM")
	}
	cfg := &tls.Config{RootCAs: pool, ServerName: "localhost", MinVersion: tls.VersionTLS13}
	if certPEM != nil {
		pair, err := tls.X509KeyPair(certPEM, keyPEM)
		if err != nil {
			t.Fatal(err)
		}
		cfg.Certificates = []tls.Certificate{pair}
	}
	conn, err := grpc.NewClient(e.addr, grpc.WithTransportCredentials(credentials.NewTLS(cfg)))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	return pb.NewAuditServiceClient(conn)
}

func TestMTLSValidClientSucceedsWithCertIdentity(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	env := startMTLS(t)
	certPEM, keyPEM, err := env.ca.IssueClientCert(context.Background(), env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)

	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"}); err != nil {
		t.Fatalf("valid client rejected: %v", err)
	}
	a, err := env.st.GetAgent(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if a.InstanceID != "inst1" || a.Status != "online" {
		t.Fatalf("unexpected agent %+v", a)
	}
	if _, err := c.FetchConfig(ctx, &pb.FetchConfigRequest{InstanceId: "inst1"}); err != nil {
		t.Fatalf("fetch config: %v", err)
	}
}

func TestMTLSRejectsClientsAtHandshake(t *testing.T) {
	env := startMTLS(t)
	other, _ := newCA(t)
	otherCert, otherKey, err := other.IssueClientCert(context.Background(), env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	tests := []struct {
		name      string
		cert, key []byte
	}{
		{"no client cert", nil, nil},
		{"cert from a foreign CA", otherCert, otherKey},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
			defer cancel()
			c := env.dial(t, env.ca.CertPEM(), tt.cert, tt.key)
			_, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"})
			if err == nil {
				t.Fatal("expected the handshake to be rejected")
			}
			if code := status.Code(err); code != codes.Unavailable {
				t.Fatalf("code = %v (%v), want Unavailable (handshake failure)", code, err)
			}
			if _, err := env.st.GetAgent(ctx, "inst1"); err == nil {
				t.Fatal("rejected client must not create an agent")
			}
		})
	}
}

func TestMTLSRejectsServerNotSignedByTrustedCA(t *testing.T) {
	env := startMTLS(t)
	other, _ := newCA(t)
	certPEM, keyPEM, err := env.ca.IssueClientCert(context.Background(), env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, other.CertPEM(), certPEM, keyPEM)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1"}); err == nil {
		t.Fatal("client must not trust a server outside its CA")
	}
}

func TestMTLSIdentityMismatchIsRejectedAndStoresNothing(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	env := startMTLS(t)
	certPEM, keyPEM, err := env.ca.IssueClientCert(context.Background(), env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)

	_, err = c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "victim"})
	if status.Code(err) != codes.PermissionDenied {
		t.Fatalf("heartbeat claim mismatch: code %v, want PermissionDenied", status.Code(err))
	}
	if _, err := env.st.GetAgent(ctx, "victim"); err == nil {
		t.Fatal("mismatched heartbeat must not create an agent")
	}
	_, err = c.FetchConfig(ctx, &pb.FetchConfigRequest{InstanceId: "victim"})
	if status.Code(err) != codes.PermissionDenied {
		t.Fatalf("fetch config claim mismatch: code %v, want PermissionDenied", status.Code(err))
	}

	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	spoofed := ev("spoof", 1)
	spoofed.InstanceId = "victim"
	_ = stream.Send(spoofed)
	sum, err := stream.CloseAndRecv()
	if err != nil || sum.Accepted != 0 || sum.Rejected != 1 {
		t.Fatalf("event claim mismatch: summary %v err %v, want 0 accepted / 1 rejected", sum, err)
	}
	got, err := env.st.QueryByInstance(ctx, "victim", 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 0 {
		t.Fatalf("spoofed event stored: %+v", got)
	}
}

func TestMTLSAcceptsOwnEvents(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	env := startMTLS(t)
	certPEM, keyPEM, err := env.ca.IssueClientCert(context.Background(), env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := stream.Send(ev("e1", 1)); err != nil {
		t.Fatal(err)
	}
	sum, err := stream.CloseAndRecv()
	if err != nil || sum.Accepted != 1 {
		t.Fatalf("summary %v err %v, want 1 accepted", sum, err)
	}
}

func TestPlaintextRejectedUnlessExplicitlyAllowed(t *testing.T) {
	c, _ := setupWith(t, false)
	_, err := c.Heartbeat(context.Background(), &pb.HeartbeatRequest{InstanceId: "inst1"})
	if status.Code(err) != codes.Unauthenticated {
		t.Fatalf("plaintext without AllowInsecure: code %v, want Unauthenticated", status.Code(err))
	}
}

func TestServerTLSErrors(t *testing.T) {
	authority, dir := newCA(t)
	st, err := store.Open(filepath.Join(t.TempDir(), "e.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = st.Close() }()
	if err := authority.EnsureServerCert(context.Background(), st, dir, []string{"localhost"}); err != nil {
		t.Fatal(err)
	}
	crt, key, caf := filepath.Join(dir, "server.crt"), filepath.Join(dir, "server.key"), filepath.Join(dir, "ca.crt")
	bad := filepath.Join(dir, "bad.pem")
	if err := os.WriteFile(bad, []byte("not pem"), 0o600); err != nil {
		t.Fatal(err)
	}
	for name, args := range map[string][3]string{
		"missing cert": {filepath.Join(dir, "nope"), key, caf},
		"missing key":  {crt, filepath.Join(dir, "nope"), caf},
		"missing ca":   {crt, key, filepath.Join(dir, "nope")},
		"invalid ca":   {crt, key, bad},
	} {
		t.Run(name, func(t *testing.T) {
			if _, err := ingest.ServerTLS(args[0], args[1], args[2]); err == nil {
				t.Fatal("expected an error")
			}
		})
	}
}

func TestMTLSBadEventsAreRejectedIndividually(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	env := startMTLS(t)
	certPEM, keyPEM, err := env.ca.IssueClientCert(context.Background(), env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	empty := ev("empty", 2)
	empty.InstanceId = ""
	other := ev("other", 3)
	other.InstanceId = "victim"
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range []*pb.AuditEvent{ev("good1", 1), empty, other, ev("good2", 4)} {
		if err := stream.Send(e); err != nil {
			t.Fatalf("stream aborted by a bad event: %v", err)
		}
	}
	sum, err := stream.CloseAndRecv()
	if err != nil || sum.Accepted != 2 || sum.Rejected != 2 {
		t.Fatalf("summary %v err %v, want 2 accepted / 2 rejected", sum, err)
	}
	if got, _ := env.st.QueryByInstance(ctx, "inst1", 10); len(got) != 2 {
		t.Fatalf("stored %d events for inst1, want 2", len(got))
	}
	if got, _ := env.st.QueryByInstance(ctx, "victim", 10); len(got) != 0 {
		t.Fatalf("spoofed event stored: %+v", got)
	}
	if got, _ := env.st.QueryByInstance(ctx, "", 10); len(got) != 0 {
		t.Fatalf("empty-instance event stored: %+v", got)
	}

	// The same connection keeps working: a later stream is accepted, and an
	// all-bad stream is acknowledged with nothing stored.
	next, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := next.Send(ev("good3", 5)); err != nil {
		t.Fatal(err)
	}
	if sum, err := next.CloseAndRecv(); err != nil || sum.Accepted != 1 || sum.Rejected != 0 {
		t.Fatalf("subsequent summary %v err %v, want 1/0", sum, err)
	}
	allBad, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	e1, e2 := ev("bad1", 6), ev("bad2", 7)
	e1.InstanceId, e2.InstanceId = "", "victim"
	for _, e := range []*pb.AuditEvent{e1, e2} {
		if err := allBad.Send(e); err != nil {
			t.Fatal(err)
		}
	}
	if sum, err := allBad.CloseAndRecv(); err != nil || sum.Accepted != 0 || sum.Rejected != 2 {
		t.Fatalf("all-bad summary %v err %v, want 0/2", sum, err)
	}
	if got, _ := env.st.QueryByInstance(ctx, "inst1", 10); len(got) != 3 {
		t.Fatalf("stored %d events for inst1, want 3", len(got))
	}
}
