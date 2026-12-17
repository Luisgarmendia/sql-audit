package ca

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"time"
)

// serverRenewWindow is how long before expiry the server certificate is
// reissued.
const serverRenewWindow = 30 * 24 * time.Hour

// Reasons a server certificate is (re)issued.
const (
	reasonMissing     = "missing"
	reasonExpiring    = "expires within 30 days"
	reasonSANMismatch = "SANs do not match configured hosts"
	reasonForeignCA   = "not issued by the current CA"
)

// parseHosts splits hosts into DNS names and IP addresses.
func parseHosts(hosts []string) (dns []string, ips []net.IP, err error) {
	for _, h := range hosts {
		h = strings.TrimSpace(h)
		if h == "" {
			return nil, nil, errors.New("server host must not be empty")
		}
		if ip := net.ParseIP(h); ip != nil {
			ips = append(ips, ip)
		} else {
			dns = append(dns, h)
		}
	}
	if len(hosts) == 0 {
		return nil, nil, errors.New("at least one server host is required")
	}
	return dns, ips, nil
}

// sansMatch reports whether cert carries exactly the SANs of hosts.
func sansMatch(cert *x509.Certificate, hosts []string) (bool, error) {
	dns, ips, err := parseHosts(hosts)
	if err != nil {
		return false, err
	}
	want := map[string]bool{}
	for _, d := range dns {
		want["dns:"+strings.ToLower(d)] = true
	}
	for _, ip := range ips {
		want["ip:"+ip.String()] = true
	}
	got := map[string]bool{}
	for _, d := range cert.DNSNames {
		got["dns:"+strings.ToLower(d)] = true
	}
	for _, ip := range cert.IPAddresses {
		got["ip:"+ip.String()] = true
	}
	if len(want) != len(got) {
		return false, nil
	}
	for k := range want {
		if !got[k] {
			return false, nil
		}
	}
	return true, nil
}

// serverCertResult describes what ensureServerCert did. Reason is empty when
// the existing certificate was kept.
type serverCertResult struct {
	Reason   string
	Serial   string
	NotAfter time.Time
}

// ensureServerCert keeps a valid server certificate in dir and (re)issues it
// when it is missing, expires within 30 days, its SANs differ from hosts, or
// it was not issued by this CA. Files are written as in first issuance.
func (c *CA) ensureServerCert(ctx context.Context, rec Recorder, dir string, hosts []string) (serverCertResult, error) {
	certPath, keyPath := filepath.Join(dir, serverCert), filepath.Join(dir, serverKey)
	_, certErr := os.Stat(certPath)
	_, keyErr := os.Stat(keyPath)
	reason := ""
	switch {
	case certErr == nil && keyErr == nil:
		existing, err := readCertFile(certPath)
		if err != nil {
			return serverCertResult{}, err
		}
		ok, err := sansMatch(existing, hosts)
		if err != nil {
			return serverCertResult{}, err
		}
		switch {
		case existing.CheckSignatureFrom(c.cert) != nil:
			reason = reasonForeignCA
		case !ok:
			reason = reasonSANMismatch
		case c.now().Add(serverRenewWindow).After(existing.NotAfter):
			reason = reasonExpiring
		default:
			return serverCertResult{Serial: SerialHex(existing), NotAfter: existing.NotAfter}, nil
		}
	case certErr == nil || keyErr == nil:
		return serverCertResult{}, fmt.Errorf("incomplete server certificate state in %s", dir)
	default:
		reason = reasonMissing
	}
	certPEM, keyPEM, err := c.IssueServerCert(ctx, rec, hosts)
	if err != nil {
		return serverCertResult{}, err
	}
	defer clear(keyPEM)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return serverCertResult{}, fmt.Errorf("create dir: %w", err)
	}
	if err := writeFile(keyPath, keyPEM, 0o600); err != nil {
		return serverCertResult{}, err
	}
	if err := writeFile(certPath, certPEM, 0o644); err != nil {
		return serverCertResult{}, err
	}
	leaf, err := parseCertPEM(certPEM)
	if err != nil {
		return serverCertResult{}, err
	}
	return serverCertResult{Reason: reason, Serial: SerialHex(leaf), NotAfter: leaf.NotAfter}, nil
}

func readCertFile(path string) (*x509.Certificate, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("read %s: %w", path, err)
	}
	cert, err := parseCertPEM(data)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	return cert, nil
}

func parseCertPEM(data []byte) (*x509.Certificate, error) {
	block, _ := pem.Decode(data)
	if block == nil || block.Type != "CERTIFICATE" {
		return nil, errors.New("not a PEM certificate")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("parse certificate: %w", err)
	}
	return cert, nil
}

// EnsureServerCert writes the server certificate and its key (mode 0600) into
// dir for hosts when they do not exist, and reissues them (recording the new
// certificate) when the certificate expires within 30 days, its SANs differ
// from hosts, or it was not issued by this CA. Otherwise they are kept.
func (c *CA) EnsureServerCert(ctx context.Context, rec Recorder, dir string, hosts []string) error {
	_, err := c.ensureServerCert(ctx, rec, dir, hosts)
	return err
}

// ServerCerts keeps the gRPC server certificate current and serves it to a
// tls.Config through GetCertificate, so a renewal needs no restart.
type ServerCerts struct {
	ca    *CA
	rec   Recorder
	dir   string
	hosts []string
	log   *slog.Logger
	cur   atomic.Pointer[tls.Certificate]
}

// NewServerCerts ensures the server certificate in dir (logging a reissue with
// its reason and new not_after) and loads it.
func (c *CA) NewServerCerts(ctx context.Context, rec Recorder, dir string, hosts []string, log *slog.Logger) (*ServerCerts, error) {
	s := &ServerCerts{ca: c, rec: rec, dir: dir, hosts: hosts, log: log}
	if err := s.Check(ctx); err != nil {
		return nil, err
	}
	return s, nil
}

// Check renews the server certificate if needed and, after a renewal (or on
// the first call), loads it for GetCertificate. Call it from a single goroutine.
func (s *ServerCerts) Check(ctx context.Context) error {
	res, err := s.ca.ensureServerCert(ctx, s.rec, s.dir, s.hosts)
	if err != nil {
		return err
	}
	if res.Reason == "" && s.cur.Load() != nil {
		return nil
	}
	pair, err := tls.LoadX509KeyPair(filepath.Join(s.dir, serverCert), filepath.Join(s.dir, serverKey))
	if err != nil {
		return fmt.Errorf("load server certificate: %w", err)
	}
	s.cur.Store(&pair)
	if res.Reason != "" {
		s.log.Info("server certificate issued", "reason", res.Reason, "serial", res.Serial, "not_after", res.NotAfter.UTC().Format(time.RFC3339))
	}
	return nil
}

// GetCertificate satisfies tls.Config.GetCertificate with the current pair.
func (s *ServerCerts) GetCertificate(*tls.ClientHelloInfo) (*tls.Certificate, error) {
	return s.cur.Load(), nil
}

// Run calls Check every interval until ctx ends; failures are logged and
// retried at the next tick.
func (s *ServerCerts) Run(ctx context.Context, interval time.Duration) {
	t := time.NewTicker(interval)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.C:
			if err := s.Check(ctx); err != nil && ctx.Err() == nil {
				s.log.Error("server certificate renewal check failed", "error", err)
			}
		}
	}
}
