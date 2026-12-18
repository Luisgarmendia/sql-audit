package ingest_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"io"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"strings"
	"sync"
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
	"github.com/sqlaudit/control-plane/internal/version"
)

// agentUpdateChunkLimit mirrors agentUpdateChunkSize in the server package.
const agentUpdateChunkLimit = 1 << 20

// writeAgentBinary writes content to a fresh temp file and returns its path.
func writeAgentBinary(t *testing.T, content []byte) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "agent-bin.exe")
	if err := os.WriteFile(path, content, 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func sha256Hex(b []byte) string {
	sum := sha256.Sum256(b)
	return hex.EncodeToString(sum[:])
}

func TestDownloadAgentUpdateReassemblesExactFile(t *testing.T) {
	// More than one chunk, with bytes that vary across the whole file.
	content := make([]byte, agentUpdateChunkLimit+12345)
	for i := range content {
		content[i] = byte(i*7 + i/251)
	}
	path := writeAgentBinary(t, content)
	c, _ := setupWith(t, true, ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fixedVersion))
	ctx := context.Background()

	info, err := c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
	if err != nil {
		t.Fatal(err)
	}
	stream, err := c.DownloadAgentUpdate(ctx, &pb.DownloadAgentUpdateRequest{})
	if err != nil {
		t.Fatal(err)
	}
	var got []byte
	chunks := 0
	for {
		chunk, err := stream.Recv()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		chunks++
		if len(chunk.GetData()) > agentUpdateChunkLimit {
			t.Fatalf("chunk %d has %d bytes, limit %d", chunks, len(chunk.GetData()), agentUpdateChunkLimit)
		}
		got = append(got, chunk.GetData()...)
	}
	if chunks < 2 {
		t.Fatalf("got %d chunk(s), want at least 2 for a %d-byte file", chunks, len(content))
	}
	if len(got) != int(info.GetSize()) {
		t.Fatalf("reassembled %d bytes, info reported %d", len(got), info.GetSize())
	}
	if sum := sha256Hex(got); sum != info.GetSha256() {
		t.Fatalf("reassembled sha256 = %s, info reported %s", sum, info.GetSha256())
	}
	if !bytes.Equal(got, content) {
		t.Fatal("reassembled bytes differ from the served file")
	}
}

func TestAgentUpdateMissingBinaryIsUnavailable(t *testing.T) {
	path := filepath.Join(t.TempDir(), "agent-bin.exe")
	c, _ := setupWith(t, true, ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fixedVersion))
	ctx := context.Background()

	_, err := c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
	assertUnavailableNaming(t, err, path)

	stream, err := c.DownloadAgentUpdate(ctx, &pb.DownloadAgentUpdateRequest{})
	if err == nil {
		_, err = stream.Recv()
	}
	assertUnavailableNaming(t, err, path)
}

func assertUnavailableNaming(t *testing.T, err error, path string) {
	t.Helper()
	if status.Code(err) != codes.Unavailable {
		t.Fatalf("code = %v (%v), want Unavailable", status.Code(err), err)
	}
	if msg := status.Convert(err).Message(); !strings.Contains(msg, path) {
		t.Fatalf("error %q does not name %s", msg, path)
	}
}

func TestAgentUpdateRequiresAgentAuthentication(t *testing.T) {
	// Plaintext without the explicit insecure opt-in: the same auth error as
	// every other agent RPC.
	c, _ := setupWith(t, false)
	ctx := context.Background()

	_, err := c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
	if status.Code(err) != codes.Unauthenticated {
		t.Fatalf("info code = %v (%v), want Unauthenticated", status.Code(err), err)
	}
	stream, err := c.DownloadAgentUpdate(ctx, &pb.DownloadAgentUpdateRequest{})
	if err == nil {
		_, err = stream.Recv()
	}
	if status.Code(err) != codes.Unauthenticated {
		t.Fatalf("download code = %v (%v), want Unauthenticated", status.Code(err), err)
	}
}

func TestAgentUpdateOverMTLS(t *testing.T) {
	content := []byte("mtls served agent binary")
	path := writeAgentBinary(t, content)
	env := startMTLSWith(t, func(*ca.CA, *store.Store) []ingest.Option {
		return []ingest.Option{ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fixedVersion)}
	})
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()

	certPEM, keyPEM, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	info, err := c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if !info.GetAvailable() || info.GetSha256() != sha256Hex(content) {
		t.Fatalf("unexpected info %+v", info)
	}
	stream, err := c.DownloadAgentUpdate(ctx, &pb.DownloadAgentUpdateRequest{})
	if err != nil {
		t.Fatal(err)
	}
	var got []byte
	for {
		chunk, err := stream.Recv()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		got = append(got, chunk.GetData()...)
	}
	if !bytes.Equal(got, content) {
		t.Fatalf("downloaded %q, want %q", got, content)
	}

	// Without a client certificate the handshake fails, as for every RPC.
	anon := env.dial(t, env.ca.CertPEM(), nil, nil)
	if _, err := anon.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{}); err == nil {
		t.Fatal("unauthenticated client must not get update info")
	}
}

// fixedVersion is a version runner for tests that do not exercise probing.
func fixedVersion(context.Context, string) (string, error) { return "1.0.0", nil }

// fakeRunner records every probe and answers with a settable version.
type fakeRunner struct {
	mu    sync.Mutex
	calls int
	out   string
	err   error
}

func (f *fakeRunner) run(context.Context, string) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.calls++
	return f.out, f.err
}

func (f *fakeRunner) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.calls
}

func TestGetAgentUpdateInfoReportsProbedVersion(t *testing.T) {
	content := []byte("probed binary")
	path := writeAgentBinary(t, content)
	fr := &fakeRunner{out: "9.8.7\n"}
	c, _ := setupWith(t, true, ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fr.run))

	info, err := c.GetAgentUpdateInfo(context.Background(), &pb.GetAgentUpdateInfoRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if !info.GetAvailable() || info.GetVersion() != "9.8.7" || info.GetVersion() == version.Current() {
		t.Errorf("info = %+v, want available with probed version 9.8.7", info)
	}
	if info.GetSha256() != sha256Hex(content) || info.GetSize() != uint64(len(content)) {
		t.Errorf("sha/size = %q/%d", info.GetSha256(), info.GetSize())
	}
}

func TestGetAgentUpdateInfoUnknownVersionIsUnavailableAndLogged(t *testing.T) {
	path := writeAgentBinary(t, []byte("broken binary"))
	fr := &fakeRunner{err: errors.New("exec format error")}
	var logs bytes.Buffer
	c := setupLogged(t, &logs, ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fr.run))

	info, err := c.GetAgentUpdateInfo(context.Background(), &pb.GetAgentUpdateInfoRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if info.GetAvailable() || info.GetVersion() != "" {
		t.Errorf("info = %+v, want available=false and no version", info)
	}
	if !strings.Contains(logs.String(), "exec format error") || !strings.Contains(logs.String(), path) {
		t.Errorf("log does not name the reason and path: %q", logs.String())
	}
}

func TestGetAgentUpdateInfoCachesByFile(t *testing.T) {
	path := writeAgentBinary(t, []byte("first contents"))
	fr := &fakeRunner{out: "1.0.0"}
	c, _ := setupWith(t, true, ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fr.run))
	ctx := context.Background()
	get := func() *pb.GetAgentUpdateInfoResponse {
		info, err := c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
		if err != nil {
			t.Fatal(err)
		}
		return info
	}
	get()
	get()
	if fr.count() != 1 {
		t.Fatalf("probes after two identical calls = %d, want 1", fr.count())
	}
	fr.mu.Lock()
	fr.out = "2.0.0"
	fr.mu.Unlock()
	if err := os.WriteFile(path, []byte("second contents!"), 0o600); err != nil {
		t.Fatal(err)
	}
	info := get()
	if fr.count() != 2 || info.GetVersion() != "2.0.0" {
		t.Fatalf("after change: probes = %d, version = %q; want 2 and 2.0.0", fr.count(), info.GetVersion())
	}
}

func TestHeartbeatNeverSendsStaleTarget(t *testing.T) {
	ctx := context.Background()
	path := writeAgentBinary(t, []byte("served"))
	fr := &fakeRunner{out: "1.2.0"}
	c, st := setupWith(t, true, ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fr.run))
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"}); err != nil {
		t.Fatal(err)
	}
	if err := st.SetAgentUpdateTarget(ctx, "inst1", "1.1.0"); err != nil {
		t.Fatal(err)
	}
	resp, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"})
	if err != nil || resp.GetApplyUpdateVersion() != "" {
		t.Fatalf("stale target: resp %+v err %v, want empty apply_update_version", resp, err)
	}
	if err := st.SetAgentUpdateTarget(ctx, "inst1", "1.2.0"); err != nil {
		t.Fatal(err)
	}
	resp, err = c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"})
	if err != nil || resp.GetApplyUpdateVersion() != "1.2.0" {
		t.Fatalf("served target: resp %+v err %v, want 1.2.0", resp, err)
	}
	fr.mu.Lock()
	fr.err = errors.New("boom")
	fr.mu.Unlock()
	if err := os.WriteFile(path, []byte("served, replaced"), 0o600); err != nil {
		t.Fatal(err)
	}
	resp, err = c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"})
	if err != nil || resp.GetApplyUpdateVersion() != "" {
		t.Fatalf("unknown served version: resp %+v err %v, want empty", resp, err)
	}
}

// setupLogged is setupWith (insecure) with the server log written to w.
func setupLogged(t *testing.T, w io.Writer, extra ...ingest.Option) pb.AuditServiceClient {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "i.db"))
	if err != nil {
		t.Fatal(err)
	}
	lis := bufconn.Listen(1 << 20)
	srv := grpc.NewServer()
	opts := append([]ingest.Option{ingest.AllowInsecure()}, extra...)
	pb.RegisterAuditServiceServer(srv, ingest.NewServer(st, slog.New(slog.NewTextHandler(w, nil)), func() time.Time { return now }, opts...))
	go func() { _ = srv.Serve(lis) }()
	conn, err := grpc.NewClient("passthrough:///bufnet",
		grpc.WithContextDialer(func(context.Context, string) (net.Conn, error) { return lis.Dial() }),
		grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close(); srv.Stop(); _ = st.Close() })
	return pb.NewAuditServiceClient(conn)
}
