package ingest

import (
	"context"
	"crypto/ed25519"
	"errors"
	"io"
	"os"
	"runtime"
	"strings"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/update"
	"github.com/sqlaudit/control-plane/internal/version"
)

// agentUpdateChunkSize caps one DownloadAgentUpdate chunk at 1 MiB.
const agentUpdateChunkSize = 1 << 20

// Metadata keys an agent sends to name its own platform (Go GOOS/GOARCH
// spelling: linux, windows, darwin; amd64, arm64). Agents that send neither get
// the control plane's own platform, as before.
const (
	agentOSKey   = "x-agent-os"
	agentArchKey = "x-agent-arch"
)

// AgentBinaryResolver returns the agent binary path for a platform. cmd/controld
// resolves it from the agent-binary-dir layout.
type AgentBinaryResolver func(goos, goarch string) string

// WithAgentBinary sets the agent binary served by GetAgentUpdateInfo and
// DownloadAgentUpdate for every platform. Tests point it at a fixture.
func WithAgentBinary(path string) Option {
	return func(s *Server) { s.agentBinary = path; s.agentResolver = nil; s.served = nil }
}

// WithAgentBinaryResolver serves the agent binary of the platform each agent
// asks for. The binary of another platform cannot be run here, so its version
// is reported as the control plane's own product version (the release builds
// both from one version); the agent still checks the downloaded file with
// --version before applying it.
func WithAgentBinaryResolver(resolve AgentBinaryResolver) Option {
	return func(s *Server) { s.agentResolver = resolve; s.served = nil }
}

// WithAgentVersionRunner replaces how the served binary is run with --version.
// Tests inject it so no real executable runs.
func WithAgentVersionRunner(run version.Runner) Option {
	return func(s *Server) { s.versionRunner = run; s.served = nil }
}

// AgentUpdateSignatureResolver returns the signed descriptor published at
// release time for the served binary (os, arch, version, sha256, size).
type AgentUpdateSignatureResolver func(goos, goarch, version, sha256 string, size uint64) (update.ArtifactSignature, bool)

// WithAgentUpdateSignatures sets the source of release-signed agent update
// descriptors (normally the verified update cache status).
func WithAgentUpdateSignatures(resolve AgentUpdateSignatureResolver) Option {
	return func(s *Server) { s.updateSignatures = resolve }
}

// WithUpdatePublisher overrides the pinned release verification key. Tests
// inject a throwaway key; production uses the embedded release key.
func WithUpdatePublisher(pub ed25519.PublicKey, keyID string) Option {
	return func(s *Server) {
		s.updatePublisher = append([]byte(nil), pub...)
		s.updateKeyID = keyID
	}
}

// agentTarget is the binary one request is served: its path, platform and
// whether it can be run on this host to learn its version.
type agentTarget struct {
	path    string
	goos    string
	goarch  string
	foreign bool
}

// validPlatformToken accepts the lowercase letters, digits and underscores of
// GOOS/GOARCH names, so a value can never steer the resolver out of the layout.
func validPlatformToken(v string) bool {
	if v == "" || len(v) > 32 {
		return false
	}
	for _, r := range v {
		if (r < 'a' || r > 'z') && (r < '0' || r > '9') && r != '_' {
			return false
		}
	}
	return true
}

// agentTargetFor resolves the binary for the platform named in ctx's metadata,
// or the control plane's own platform when the agent names none.
func (s *Server) agentTargetFor(ctx context.Context) (agentTarget, error) {
	if s.agentResolver == nil {
		return agentTarget{path: s.agentBinary, goos: runtime.GOOS, goarch: runtime.GOARCH}, nil
	}
	goos, goarch := runtime.GOOS, runtime.GOARCH
	md, _ := metadata.FromIncomingContext(ctx)
	osVals, archVals := md.Get(agentOSKey), md.Get(agentArchKey)
	if len(osVals) > 0 || len(archVals) > 0 {
		if len(osVals) != 1 || len(archVals) != 1 || !validPlatformToken(osVals[0]) || !validPlatformToken(archVals[0]) {
			return agentTarget{}, status.Error(codes.InvalidArgument, "x-agent-os and x-agent-arch must both be set to a GOOS/GOARCH name")
		}
		goos, goarch = osVals[0], archVals[0]
	}
	return agentTarget{
		path:    s.agentResolver(goos, goarch),
		goos:    goos,
		goarch:  goarch,
		foreign: goos != runtime.GOOS || goarch != runtime.GOARCH,
	}, nil
}

// servedBinary returns the probe of the served binary, built on first use.
func (s *Server) servedBinary(t agentTarget) *version.Served {
	s.servedMu.Lock()
	defer s.servedMu.Unlock()
	if s.served == nil {
		s.served = map[string]*version.Served{}
	}
	key := t.path
	if t.foreign {
		key = "foreign:" + t.path
	}
	if v, ok := s.served[key]; ok {
		return v
	}
	run := s.versionRunner
	if t.foreign {
		run = func(context.Context, string) (string, error) { return version.Current(), nil }
	}
	v := version.NewServed(t.path, run)
	s.served[key] = v
	return v
}

// ServedAgentVersion returns the version of the agent binary served for the
// control plane's own platform, or "" when it cannot be obtained (the reason is
// logged).
func (s *Server) ServedAgentVersion(ctx context.Context) string {
	t, err := s.agentTargetFor(context.Background())
	if err != nil {
		return ""
	}
	v, err := s.servedBinary(t).Version(ctx)
	if err != nil {
		s.log.Warn("served agent version unknown", "path", t.path, "error", err)
		return ""
	}
	return v
}

// agentBinaryError is the gRPC error for a missing or unreadable agent binary.
// It always names the path so an operator knows which file to fix.
func agentBinaryError(path string, err error) error {
	return status.Errorf(codes.Unavailable, "agent binary unavailable: %s: %v", path, err)
}

// openAgentBinary opens the agent binary of t.
func openAgentBinary(t agentTarget) (*os.File, error) {
	if t.path == "" {
		return nil, status.Error(codes.Unavailable, "agent binary is not configured")
	}
	f, err := os.Open(t.path)
	if err != nil {
		return nil, agentBinaryError(t.path, err)
	}
	return f, nil
}

// GetAgentUpdateInfo describes the agent binary DownloadAgentUpdate serves: the
// version the file itself reports with --version, and the sha256 and size of the
// exact bytes. When the version cannot be obtained, available is false.
func (s *Server) GetAgentUpdateInfo(ctx context.Context, _ *pb.GetAgentUpdateInfoRequest) (*pb.GetAgentUpdateInfoResponse, error) {
	if _, err := s.identify(ctx); err != nil {
		return nil, err
	}
	t, err := s.agentTargetFor(ctx)
	if err != nil {
		return nil, err
	}
	if t.path == "" {
		return nil, status.Error(codes.Unavailable, "agent binary is not configured")
	}
	info, err := s.servedBinary(t).Info(ctx)
	if err != nil && info.Sha256 == "" {
		s.log.Error("read agent binary failed", "path", t.path, "error", err)
		return nil, agentBinaryError(t.path, err)
	}
	if err != nil {
		s.log.Warn("served agent version unknown", "path", t.path, "error", err)
		return &pb.GetAgentUpdateInfoResponse{Available: false}, nil
	}
	sig, ok := s.updateSignatureFor(t, info.Version, strings.ToLower(info.Sha256), uint64(info.Size))
	if !ok {
		return &pb.GetAgentUpdateInfoResponse{Available: false}, nil
	}
	rawSig, err := sig.SignatureBytes()
	if err != nil {
		s.log.Warn("signed agent update descriptor has no valid signature", "path", t.path, "error", err)
		return &pb.GetAgentUpdateInfoResponse{Available: false}, nil
	}
	var nextKey *pb.NextKey
	if sig.NextKey != nil {
		nextKey = &pb.NextKey{KeyId: sig.NextKey.KeyID, PublicKey: sig.NextKey.PublicKey}
	}
	return &pb.GetAgentUpdateInfoResponse{
		Available: true,
		Version:   info.Version,
		Sha256:    info.Sha256,
		Size:      uint64(info.Size),
		Signature: rawSig,
		KeyId:     sig.KeyID,
		Expires:   sig.Expires,
		NextKey:   nextKey,
	}, nil
}

// updateSignatureFor resolves and verifies the release-signed descriptor for
// the served binary. Missing, unknown or invalid signatures yield ok=false so
// the control plane never serves an unsigned update.
func (s *Server) updateSignatureFor(t agentTarget, version, sha256 string, size uint64) (update.ArtifactSignature, bool) {
	if s.updateSignatures == nil {
		s.log.Warn("served agent binary has no signed update descriptor", "path", t.path, "version", version)
		return update.ArtifactSignature{}, false
	}
	sig, ok := s.updateSignatures(t.goos, t.goarch, version, sha256, size)
	if !ok {
		s.log.Warn("served agent binary has no matching signed update descriptor", "path", t.path, "os", t.goos, "arch", t.goarch, "version", version, "size", size)
		return update.ArtifactSignature{}, false
	}
	pub := ed25519.PublicKey(s.updatePublisher)
	keyID := s.updateKeyID
	if len(pub) == 0 {
		var err error
		pub, err = update.ReleasePublicKey()
		if err != nil {
			s.log.Error("release verification key is invalid", "error", err)
			return update.ArtifactSignature{}, false
		}
		keyID = update.ReleaseKeyID
	}
	if sig.Version != version || sig.Size != size || !strings.EqualFold(sig.SHA256, sha256) {
		s.log.Warn("signed agent update descriptor does not match the served binary", "path", t.path, "version", version)
		return update.ArtifactSignature{}, false
	}
	if err := sig.Verify(pub, keyID); err != nil {
		s.log.Warn("signed agent update descriptor is invalid", "path", t.path, "error", err)
		return update.ArtifactSignature{}, false
	}
	if _, err := sig.SignatureBytes(); err != nil {
		s.log.Warn("signed agent update descriptor has no valid signature", "path", t.path, "error", err)
		return update.ArtifactSignature{}, false
	}
	return sig, true
}

// DownloadAgentUpdate streams the agent binary in chunks of at most 1 MiB.
func (s *Server) DownloadAgentUpdate(_ *pb.DownloadAgentUpdateRequest, stream pb.AuditService_DownloadAgentUpdateServer) error {
	if _, err := s.identify(stream.Context()); err != nil {
		return err
	}
	t, err := s.agentTargetFor(stream.Context())
	if err != nil {
		return err
	}
	f, err := openAgentBinary(t)
	if err != nil {
		return err
	}
	defer func() { _ = f.Close() }()
	buf := make([]byte, agentUpdateChunkSize)
	var sent int64
	for {
		n, readErr := f.Read(buf)
		if n > 0 {
			if err := stream.Send(&pb.DownloadAgentUpdateResponse{Data: buf[:n]}); err != nil {
				return err
			}
			sent += int64(n)
		}
		if errors.Is(readErr, io.EOF) {
			break
		}
		if readErr != nil {
			s.log.Error("read agent binary failed", "path", t.path, "error", readErr)
			return agentBinaryError(t.path, readErr)
		}
	}
	s.log.Info("agent update downloaded", "path", t.path, "bytes", sent)
	return nil
}
