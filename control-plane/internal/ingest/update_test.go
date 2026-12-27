package ingest_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"io"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
	"google.golang.org/grpc/test/bufconn"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/update"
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
	key := newTestUpdateKey(t)
	opts := append([]ingest.Option{ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fixedVersion)}, key.options()...)
	c, _ := setupWith(t, true, opts...)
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
	key := newTestUpdateKey(t)
	env := startMTLSWith(t, func(*ca.CA, *store.Store) []ingest.Option {
		opts := []ingest.Option{ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fixedVersion)}
		return append(opts, key.options()...)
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
	key := newTestUpdateKey(t)
	opts := append([]ingest.Option{ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fr.run)}, key.options()...)
	c, _ := setupWith(t, true, opts...)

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
	key := newTestUpdateKey(t)
	opts := append([]ingest.Option{ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fr.run)}, key.options()...)
	c, _ := setupWith(t, true, opts...)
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

// platformCtx is an agent call that names its own platform.
func platformCtx(goos, goarch string) context.Context {
	return metadata.AppendToOutgoingContext(context.Background(), "x-agent-os", goos, "x-agent-arch", goarch)
}

func downloadAll(t *testing.T, c pb.AuditServiceClient, ctx context.Context) []byte {
	t.Helper()
	stream, err := c.DownloadAgentUpdate(ctx, &pb.DownloadAgentUpdateRequest{})
	if err != nil {
		t.Fatal(err)
	}
	var got []byte
	for {
		chunk, err := stream.Recv()
		if errors.Is(err, io.EOF) {
			return got
		}
		if err != nil {
			t.Fatal(err)
		}
		got = append(got, chunk.GetData()...)
	}
}

func TestAgentUpdateServesTheBinaryOfTheRequestedPlatform(t *testing.T) {
	prev := version.Version
	version.Version = "2.0.0"
	t.Cleanup(func() { version.Version = prev })
	hostOS, hostArch := runtime.GOOS, runtime.GOARCH
	native, foreign := []byte("native agent"), []byte("foreign agent")
	var asked [][2]string
	var mu sync.Mutex
	resolver := func(goos, goarch string) string {
		mu.Lock()
		asked = append(asked, [2]string{goos, goarch})
		mu.Unlock()
		dir := t.TempDir()
		content := foreign
		if goos == hostOS && goarch == hostArch {
			content = native
		}
		path := filepath.Join(dir, "agent")
		if goos == "nobinary" {
			return filepath.Join(dir, "missing")
		}
		if err := os.WriteFile(path, content, 0o600); err != nil {
			t.Fatal(err)
		}
		return path
	}
	key := newTestUpdateKey(t)
	opts := append([]ingest.Option{ingest.WithAgentBinaryResolver(resolver), ingest.WithAgentVersionRunner(fixedVersion)}, key.options()...)
	c, _ := setupWith(t, true, opts...)

	// The host platform is probed with --version (runner reports 1.0.0).
	ctx := platformCtx(hostOS, hostArch)
	info, err := c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
	if err != nil || info.GetVersion() != "1.0.0" || info.GetSha256() != sha256Hex(native) {
		t.Fatalf("native info = %+v, %v", info, err)
	}
	if got := downloadAll(t, c, ctx); !bytes.Equal(got, native) {
		t.Fatalf("native download = %q", got)
	}

	// Another platform's binary cannot be run here: it is served with the
	// control plane's own product version, exact sha256 and bytes.
	ctx = platformCtx("zzos", "zzarch")
	info, err = c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
	if err != nil || !info.GetAvailable() || info.GetVersion() != "2.0.0" || info.GetSha256() != sha256Hex(foreign) || info.GetSize() != uint64(len(foreign)) {
		t.Fatalf("foreign info = %+v, %v", info, err)
	}
	if got := downloadAll(t, c, ctx); !bytes.Equal(got, foreign) {
		t.Fatalf("foreign download = %q", got)
	}

	// No platform metadata (older agents): the control plane's own platform.
	asked = nil
	if got := downloadAll(t, c, context.Background()); !bytes.Equal(got, native) {
		t.Fatalf("default download = %q", got)
	}
	if len(asked) != 1 || asked[0] != [2]string{hostOS, hostArch} {
		t.Fatalf("resolver asked %v, want the host platform", asked)
	}

	// A platform with no binary names the file it looked for.
	_, err = c.GetAgentUpdateInfo(platformCtx("nobinary", "amd64"), &pb.GetAgentUpdateInfoRequest{})
	if status.Code(err) != codes.Unavailable {
		t.Fatalf("missing platform code = %v (%v), want Unavailable", status.Code(err), err)
	}
}

func TestAgentUpdateRejectsMalformedPlatform(t *testing.T) {
	called := false
	c, _ := setupWith(t, true, ingest.WithAgentBinaryResolver(func(string, string) string { called = true; return "" }))
	for name, ctx := range map[string]context.Context{
		"path in os":    platformCtx("../etc", "amd64"),
		"upper case":    platformCtx("Linux", "amd64"),
		"empty arch":    platformCtx("linux", ""),
		"only os given": metadata.AppendToOutgoingContext(context.Background(), "x-agent-os", "linux"),
	} {
		t.Run(name, func(t *testing.T) {
			_, err := c.GetAgentUpdateInfo(ctx, &pb.GetAgentUpdateInfoRequest{})
			if status.Code(err) != codes.InvalidArgument {
				t.Fatalf("info code = %v (%v), want InvalidArgument", status.Code(err), err)
			}
			stream, err := c.DownloadAgentUpdate(ctx, &pb.DownloadAgentUpdateRequest{})
			if err == nil {
				_, err = stream.Recv()
			}
			if status.Code(err) != codes.InvalidArgument {
				t.Fatalf("download code = %v (%v), want InvalidArgument", status.Code(err), err)
			}
		})
	}
	if called {
		t.Fatal("resolver ran for a malformed platform")
	}
}

type testUpdateKey struct {
	pub  ed25519.PublicKey
	priv ed25519.PrivateKey
	id   string
}

func newTestUpdateKey(t *testing.T) testUpdateKey {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	return testUpdateKey{pub: pub, priv: priv, id: "test-update-key"}
}

func (k testUpdateKey) options() []ingest.Option {
	return []ingest.Option{
		ingest.WithUpdatePublisher(k.pub, k.id),
		ingest.WithAgentUpdateSignatures(func(_, _, version, sha string, size uint64) (update.ArtifactSignature, bool) {
			sig, err := update.SignArtifact(k.priv, k.id, version, size, sha)
			if err != nil {
				return update.ArtifactSignature{}, false
			}
			return sig, true
		}),
	}
}

func TestGetAgentUpdateInfoCarriesPublisherSignature(t *testing.T) {
	content := []byte("signed served agent binary")
	path := writeAgentBinary(t, content)
	key := newTestUpdateKey(t)
	opts := append([]ingest.Option{ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(func(context.Context, string) (string, error) { return "9.8.7", nil })}, key.options()...)
	c, _ := setupWith(t, true, opts...)

	info, err := c.GetAgentUpdateInfo(context.Background(), &pb.GetAgentUpdateInfoRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if !info.GetAvailable() || info.GetKeyId() != key.id {
		t.Fatalf("info = %+v, want available with key_id %q", info, key.id)
	}
	want, err := update.SignArtifact(key.priv, key.id, "9.8.7", uint64(len(content)), sha256Hex(content))
	if err != nil {
		t.Fatal(err)
	}
	wantBytes, err := want.SignatureBytes()
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(info.GetSignature(), wantBytes) {
		t.Fatalf("signature = %x, want %x", info.GetSignature(), wantBytes)
	}
	if err := want.Verify(key.pub, key.id); err != nil {
		t.Fatalf("served signature does not verify: %v", err)
	}
}

func TestGetAgentUpdateInfoRefusesUnsignedOrWrongKeyDescriptor(t *testing.T) {
	content := []byte("served agent binary")
	path := writeAgentBinary(t, content)
	good := newTestUpdateKey(t)
	bad := newTestUpdateKey(t)
	tampered := func() (update.ArtifactSignature, bool) {
		sig, err := update.SignArtifact(good.priv, good.id, "8.8.8", uint64(len(content)), sha256Hex(content))
		if err != nil {
			return update.ArtifactSignature{}, false
		}
		return sig, true
	}
	cases := map[string][]ingest.Option{
		"missing provider": {ingest.WithUpdatePublisher(good.pub, good.id)},
		"wrong key": {
			ingest.WithUpdatePublisher(good.pub, good.id),
			ingest.WithAgentUpdateSignatures(func(_, _, version, sha string, size uint64) (update.ArtifactSignature, bool) {
				sig, err := update.SignArtifact(bad.priv, bad.id, version, size, sha)
				return sig, err == nil
			}),
		},
		"tampered payload": {
			ingest.WithUpdatePublisher(good.pub, good.id),
			ingest.WithAgentUpdateSignatures(func(string, string, string, string, uint64) (update.ArtifactSignature, bool) {
				return tampered()
			}),
		},
	}
	for name, extra := range cases {
		t.Run(name, func(t *testing.T) {
			opts := append([]ingest.Option{ingest.WithAgentBinary(path), ingest.WithAgentVersionRunner(fixedVersion)}, extra...)
			c, _ := setupWith(t, true, opts...)
			info, err := c.GetAgentUpdateInfo(context.Background(), &pb.GetAgentUpdateInfoRequest{})
			if err != nil {
				t.Fatal(err)
			}
			if info.GetAvailable() || len(info.GetSignature()) != 0 || info.GetKeyId() != "" {
				t.Fatalf("info = %+v, want unsigned/refused descriptor", info)
			}
		})
	}
}

func TestGetAgentUpdateInfoCarriesManifestExpiryAndNextKey(t *testing.T) {
	content := []byte("served agent binary with rotation metadata")
	path := writeAgentBinary(t, content)
	key := newTestUpdateKey(t)
	nextPub, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	nextKey := &update.NextKey{KeyID: "next-update-key", PublicKey: base64.StdEncoding.EncodeToString(nextPub)}
	resolver := func(_, _, version, sha string, size uint64) (update.ArtifactSignature, bool) {
		sig, err := update.SignArtifact(key.priv, key.id, version, size, sha)
		if err != nil {
			return update.ArtifactSignature{}, false
		}
		sig.Expires = "2030-01-02T03:04:05Z"
		sig.NextKey = nextKey
		return sig, true
	}
	c, _ := setupWith(t, true,
		ingest.WithAgentBinary(path),
		ingest.WithAgentVersionRunner(func(context.Context, string) (string, error) { return "9.8.7", nil }),
		ingest.WithUpdatePublisher(key.pub, key.id),
		ingest.WithAgentUpdateSignatures(resolver),
	)
	info, err := c.GetAgentUpdateInfo(context.Background(), &pb.GetAgentUpdateInfoRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if !info.GetAvailable() || info.GetExpires() != "2030-01-02T03:04:05Z" {
		t.Fatalf("info = %+v, want available with expiry", info)
	}
	if info.GetNextKey() == nil || info.GetNextKey().GetKeyId() != nextKey.KeyID || info.GetNextKey().GetPublicKey() != nextKey.PublicKey {
		t.Fatalf("next_key = %+v, want %+v", info.GetNextKey(), nextKey)
	}
}
