package ingest

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"os"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials"
	"google.golang.org/grpc/peer"
	"google.golang.org/grpc/status"

	"github.com/sqlaudit/control-plane/internal/ca"
)

// ServerTLS builds the gRPC transport credentials for mutual TLS (ADR A3/A8):
// the server presents certFile/keyFile and only accepts clients whose
// certificate chains to the CA in caFile.
func ServerTLS(certFile, keyFile, caFile string) (credentials.TransportCredentials, error) {
	pair, err := tls.LoadX509KeyPair(certFile, keyFile)
	if err != nil {
		return nil, fmt.Errorf("load server certificate: %w", err)
	}
	caPEM, err := os.ReadFile(caFile)
	if err != nil {
		return nil, fmt.Errorf("read client CA: %w", err)
	}
	pool := x509.NewCertPool()
	if !pool.AppendCertsFromPEM(caPEM) {
		return nil, fmt.Errorf("client CA %s contains no PEM certificate", caFile)
	}
	return credentials.NewTLS(&tls.Config{
		Certificates: []tls.Certificate{pair},
		ClientCAs:    pool,
		ClientAuth:   tls.RequireAndVerifyClientCert,
		MinVersion:   tls.VersionTLS13,
	}), nil
}

// identify returns the agent identity of the verified client certificate of
// the RPC. Connections without TLS are rejected unless the server was built
// with AllowInsecure, in which case the identity is empty.
func (s *Server) identify(ctx context.Context) (string, error) {
	p, ok := peer.FromContext(ctx)
	var info credentials.TLSInfo
	if ok {
		info, ok = p.AuthInfo.(credentials.TLSInfo)
	}
	if !ok {
		if s.allowInsecure {
			return "", nil
		}
		return "", status.Error(codes.Unauthenticated, "client certificate required")
	}
	if len(info.State.VerifiedChains) == 0 || len(info.State.VerifiedChains[0]) == 0 {
		return "", status.Error(codes.Unauthenticated, "client certificate required")
	}
	leaf := info.State.VerifiedChains[0][0]
	id, err := ca.ClientIdentity(leaf)
	if err != nil {
		s.log.Warn("invalid client certificate identity", "error", err)
		return "", status.Error(codes.Unauthenticated, "invalid client certificate identity")
	}
	// Revocation is checked before any handler writes. Each call costs at
	// most two primary-key lookups (see store.CertificateStatus), so there is
	// no cache to invalidate and a revocation applies to the next RPC.
	serial := ca.SerialHex(leaf)
	cs, err := s.store.CertificateStatus(ctx, serial, id)
	if err != nil {
		s.log.Error("certificate status lookup failed", "agent_id", id, "serial", serial, "error", err)
		return "", status.Error(codes.Internal, "certificate status check failed")
	}
	switch {
	case cs.Revoked || (!cs.Known && cs.IdentityRevoked):
		s.logOnce(s.loggedDeny, serial+"@"+remoteAddr(p), func() {
			s.log.Warn("revoked client certificate rejected", "agent_id", id, "serial", serial)
		})
		return "", status.Error(codes.PermissionDenied, "client certificate revoked")
	case !cs.Known:
		s.logOnce(s.loggedUnreg, serial, func() {
			s.log.Warn("unregistered certificate", "agent_id", id, "serial", serial)
		})
	}
	return id, nil
}

func remoteAddr(p *peer.Peer) string {
	if p.Addr == nil {
		return ""
	}
	return p.Addr.String()
}

// logOnce runs emit the first time key is seen in set.
func (s *Server) logOnce(set map[string]struct{}, key string, emit func()) {
	s.logMu.Lock()
	_, seen := set[key]
	if !seen {
		if len(set) >= maxLoggedKeys {
			clear(set)
		}
		set[key] = struct{}{}
	}
	s.logMu.Unlock()
	if !seen {
		emit()
	}
}

// checkClaim rejects a request whose claimed instance id differs from the
// certificate identity. An empty identity (insecure mode) accepts any claim.
func checkClaim(identity, instanceID string) error {
	if identity != "" && identity != instanceID {
		return errors.New("claim mismatch")
	}
	return nil
}
