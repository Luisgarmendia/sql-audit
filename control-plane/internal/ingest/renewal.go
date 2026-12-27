package ingest

import (
	"context"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"strings"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	"github.com/sqlaudit/control-plane/internal/ca"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

// RenewalSigner mints and records a renewed client certificate for identity
// from csrPEM. *ca.CA's IssueClientCertFromCSR satisfies it.
type RenewalSigner func(ctx context.Context, rec ca.Recorder, identity string, csrPEM []byte) (certPEM, chainPEM []byte, err error)

// WithRenewalSigner configures certificate renewal. Without it RenewCertificate
// returns Unimplemented.
func WithRenewalSigner(sign RenewalSigner) Option {
	return func(s *Server) { s.renewSigner = sign }
}

// renewalRecorder records renewed certificates through the non-clearing path:
// it refuses revoked identities and never clears an instance's revocation.
type renewalRecorder struct{ store Store }

func (r renewalRecorder) RecordCertificate(ctx context.Context, c store.IssuedCert) error {
	return r.store.RecordRenewedClientCert(ctx, c)
}

// RenewCertificate issues a fresh client certificate for the identity of the
// presented client certificate. The identity is never taken from the request:
// a CSR naming another identity is rejected. Revoked serials and legacy-revoked
// identities fail before issuance, and the recording transaction re-checks
// revocation and rate limiting atomically.
func (s *Server) RenewCertificate(ctx context.Context, req *pb.RenewCertificateRequest) (*pb.RenewCertificateResponse, error) {
	if s.renewSigner == nil {
		return nil, status.Error(codes.Unimplemented, "certificate renewal is not configured")
	}
	identity, err := s.identify(ctx)
	if err != nil {
		return nil, err
	}
	if identity == "" {
		// AllowInsecure has no verified client certificate, so there is no
		// authenticated identity a renewal could be bound to.
		return nil, status.Error(codes.Unauthenticated, "client certificate required for certificate renewal")
	}
	certPEM, chainPEM, err := s.renewSigner(ctx, renewalRecorder{store: s.store}, identity, req.GetCsrPem())
	if err != nil {
		switch {
		case errors.Is(err, store.ErrRenewalRevoked):
			s.log.Warn("certificate renewal denied: identity revoked", "agent_id", identity)
			return nil, status.Error(codes.PermissionDenied, "certificate renewal denied: identity revoked")
		case errors.Is(err, store.ErrRenewalRateLimited):
			s.log.Warn("certificate renewal rate limited", "agent_id", identity)
			return nil, status.Error(codes.ResourceExhausted, "certificate renewal rate limit exceeded; retry later")
		case invalidRenewalRequest(err):
			s.log.Warn("certificate renewal rejected: invalid certificate request", "agent_id", identity)
			return nil, status.Error(codes.InvalidArgument, "invalid certificate request")
		default:
			s.log.Error("certificate renewal failed", "agent_id", identity, "error", err)
			return nil, status.Error(codes.Internal, "certificate renewal failed")
		}
	}
	serial, notAfter, err := issuedCertInfo(certPEM)
	if err != nil {
		s.log.Error("parse renewed certificate failed", "agent_id", identity, "error", err)
		return nil, status.Error(codes.Internal, "certificate renewal failed")
	}
	s.publishAgentStatus(identity, identity, store.AgentStatusOnline, true, map[string]any{"reason": "cert_renewed"})
	s.log.Info("client certificate renewed", "agent_id", identity, "serial", serial, "not_after_unix", notAfter)
	return &pb.RenewCertificateResponse{
		CertificatePem: certPEM,
		ChainPem:       chainPEM,
		NotAfterUnix:   notAfter,
	}, nil
}

// invalidRenewalRequest reports whether err is a CSR validation failure from
// ca.IssueClientCertFromCSR (as opposed to a signing or recording failure).
func invalidRenewalRequest(err error) bool {
	msg := err.Error()
	for _, prefix := range []string{
		"identity must be",
		"identity longer than",
		"identity contains forbidden characters",
		"CSR PEM block is",
		"parse certificate request:",
		"verify certificate request signature:",
		"certificate request ",
	} {
		if strings.HasPrefix(msg, prefix) {
			return true
		}
	}
	return false
}

// issuedCertInfo returns the issued certificate's serial and NotAfter in UTC
// Unix seconds, computed from the certificate itself rather than request data.
func issuedCertInfo(certPEM []byte) (serial string, notAfterUnix int64, err error) {
	block, _ := pem.Decode(certPEM)
	if block == nil || block.Type != "CERTIFICATE" {
		return "", 0, errors.New("issued certificate is not a PEM certificate")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		return "", 0, fmt.Errorf("parse issued certificate: %w", err)
	}
	return ca.SerialHex(cert), cert.NotAfter.UTC().Unix(), nil
}
