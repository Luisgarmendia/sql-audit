package ingest_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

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

func TestGetAgentUpdateInfoReportsServedBinary(t *testing.T) {
	content := []byte("agent update binary contents")
	path := writeAgentBinary(t, content)
	c, _ := setupWith(t, true, ingest.WithAgentBinary(path))

	info, err := c.GetAgentUpdateInfo(context.Background(), &pb.GetAgentUpdateInfoRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if !info.GetAvailable() {
		t.Error("available = false, want true")
	}
	if info.GetVersion() != version.Current() {
		t.Errorf("version = %q, want %q", info.GetVersion(), version.Current())
	}
	if info.GetSha256() != sha256Hex(content) {
		t.Errorf("sha256 = %q, want %q", info.GetSha256(), sha256Hex(content))
	}
	if info.GetSize() != uint64(len(content)) {
		t.Errorf("size = %d, want %d", info.GetSize(), len(content))
	}
}

func TestDownloadAgentUpdateReassemblesExactFile(t *testing.T) {
	// More than one chunk, with bytes that vary across the whole file.
	content := make([]byte, agentUpdateChunkLimit+12345)
	for i := range content {
		content[i] = byte(i*7 + i/251)
	}
	path := writeAgentBinary(t, content)
	c, _ := setupWith(t, true, ingest.WithAgentBinary(path))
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
	c, _ := setupWith(t, true, ingest.WithAgentBinary(path))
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
		return []ingest.Option{ingest.WithAgentBinary(path)}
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
