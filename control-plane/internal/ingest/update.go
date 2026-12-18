package ingest

import (
	"context"
	"errors"
	"io"
	"os"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/version"
)

// agentUpdateChunkSize caps one DownloadAgentUpdate chunk at 1 MiB.
const agentUpdateChunkSize = 1 << 20

// WithAgentBinary sets the agent binary served by GetAgentUpdateInfo and
// DownloadAgentUpdate. cmd/controld resolves the path from the host
// installation; tests point it at a fixture.
func WithAgentBinary(path string) Option {
	return func(s *Server) { s.agentBinary = path; s.served = nil }
}

// WithAgentVersionRunner replaces how the served binary is run with --version.
// Tests inject it so no real executable runs.
func WithAgentVersionRunner(run version.Runner) Option {
	return func(s *Server) { s.versionRunner = run; s.served = nil }
}

// servedBinary returns the probe of the served binary, built on first use.
func (s *Server) servedBinary() *version.Served {
	s.servedMu.Lock()
	defer s.servedMu.Unlock()
	if s.served == nil {
		s.served = version.NewServed(s.agentBinary, s.versionRunner)
	}
	return s.served
}

// ServedAgentVersion returns the version of the served agent binary, or "" when
// it cannot be obtained (the reason is logged).
func (s *Server) ServedAgentVersion(ctx context.Context) string {
	v, err := s.servedBinary().Version(ctx)
	if err != nil {
		s.log.Warn("served agent version unknown", "path", s.agentBinary, "error", err)
		return ""
	}
	return v
}

// agentBinaryError is the gRPC error for a missing or unreadable agent binary.
// It always names the path so an operator knows which file to fix.
func agentBinaryError(path string, err error) error {
	return status.Errorf(codes.Unavailable, "agent binary unavailable: %s: %v", path, err)
}

// openAgentBinary opens the served agent binary.
func (s *Server) openAgentBinary() (*os.File, error) {
	if s.agentBinary == "" {
		return nil, status.Error(codes.Unavailable, "agent binary is not configured")
	}
	f, err := os.Open(s.agentBinary)
	if err != nil {
		return nil, agentBinaryError(s.agentBinary, err)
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
	if s.agentBinary == "" {
		return nil, status.Error(codes.Unavailable, "agent binary is not configured")
	}
	info, err := s.servedBinary().Info(ctx)
	if err != nil && info.Sha256 == "" {
		s.log.Error("read agent binary failed", "path", s.agentBinary, "error", err)
		return nil, agentBinaryError(s.agentBinary, err)
	}
	if err != nil {
		s.log.Warn("served agent version unknown", "path", s.agentBinary, "error", err)
		return &pb.GetAgentUpdateInfoResponse{Available: false}, nil
	}
	return &pb.GetAgentUpdateInfoResponse{
		Available: true,
		Version:   info.Version,
		Sha256:    info.Sha256,
		Size:      uint64(info.Size),
	}, nil
}

// DownloadAgentUpdate streams the agent binary in chunks of at most 1 MiB.
func (s *Server) DownloadAgentUpdate(_ *pb.DownloadAgentUpdateRequest, stream pb.AuditService_DownloadAgentUpdateServer) error {
	if _, err := s.identify(stream.Context()); err != nil {
		return err
	}
	f, err := s.openAgentBinary()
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
			s.log.Error("read agent binary failed", "path", s.agentBinary, "error", readErr)
			return agentBinaryError(s.agentBinary, readErr)
		}
	}
	s.log.Info("agent update downloaded", "path", s.agentBinary, "bytes", sent)
	return nil
}
