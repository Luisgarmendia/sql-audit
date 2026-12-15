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
	id, err := ca.ClientIdentity(info.State.VerifiedChains[0][0])
	if err != nil {
		s.log.Warn("invalid client certificate identity", "error", err)
		return "", status.Error(codes.Unauthenticated, "invalid client certificate identity")
	}
	return id, nil
}

// checkClaim rejects a request whose claimed instance id differs from the
// certificate identity. An empty identity (insecure mode) accepts any claim.
func checkClaim(identity, instanceID string) error {
	if identity != "" && identity != instanceID {
		return errors.New("claim mismatch")
	}
	return nil
}
