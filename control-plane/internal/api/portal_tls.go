package api

import (
	"context"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
	"log/slog"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"sync"
	"time"
)

const (
	// portalTLSReloadInterval is the background poll interval for certificate
	// files changed by external renewal tools.
	portalTLSReloadInterval = 15 * time.Second
	// portalTLSCheckInterval bounds file stat checks triggered by handshakes.
	portalTLSCheckInterval = time.Second
	// maxPortalTLSBodyBytes caps PUT /api/settings/tls (full chain + key).
	maxPortalTLSBodyBytes = 256 << 10
)

var (
	errPortalInvalidCertificate = errors.New("invalid certificate")
	errPortalInvalidPrivateKey  = errors.New("invalid private key")
	errPortalCertKeyMismatch    = errors.New("certificate and key do not match")
	errPortalCertExpired        = errors.New("certificate is expired")
	errPortalCertNotYetValid    = errors.New("certificate is not yet valid")
)

type portalTLSStamp struct {
	certMod  time.Time
	keyMod   time.Time
	certSize int64
	keySize  int64
}

// PortalTLS is the live, reloadable TLS certificate holder for the HTTP API.
// It serves TLS through tls.Config.GetCertificate and atomically swaps the
// certificate only after a replacement pair loads and parses cleanly.
type PortalTLS struct {
	certFile string
	keyFile  string
	log      *slog.Logger

	mu        sync.Mutex
	cert      tls.Certificate
	leaf      *x509.Certificate
	loaded    portalTLSStamp
	loadedOK  bool
	failed    portalTLSStamp
	failedSet bool
	failedErr error
	lastErr   string
	lastCheck time.Time
	minCheck  time.Duration

	// renameFile is os.Rename in production; tests may inject a failure.
	renameFile func(oldpath, newpath string) error
}

// NewPortalTLS loads the configured HTTPS certificate/key pair for the HTTP
// API and returns a holder that reloads it when the files change. An invalid
// pair fails startup exactly like LoadHTTPTLSConfig.
func NewPortalTLS(certFile, keyFile string, log *slog.Logger) (*PortalTLS, error) {
	if log == nil {
		log = slog.Default()
	}
	pair, leaf, err := loadPortalTLSPair(certFile, keyFile)
	if err != nil {
		return nil, fmt.Errorf("load http tls certificate/key: %w", err)
	}
	stamp, err := portalTLSStampFiles(certFile, keyFile)
	if err != nil {
		return nil, fmt.Errorf("load http tls certificate/key: %w", err)
	}
	return &PortalTLS{
		certFile: certFile, keyFile: keyFile, log: log,
		cert: pair, leaf: leaf, loaded: stamp, loadedOK: true,
		lastCheck: time.Now(), minCheck: portalTLSCheckInterval, renameFile: os.Rename,
	}, nil
}

// TLSConfig returns the server TLS configuration backed by the live holder.
func (p *PortalTLS) TLSConfig() *tls.Config {
	return &tls.Config{
		MinVersion:     tls.VersionTLS12,
		GetCertificate: p.GetCertificate,
	}
}

// GetCertificate serves the currently loaded certificate, reloading from the
// configured files at most once per throttle interval.
func (p *PortalTLS) GetCertificate(*tls.ClientHelloInfo) (*tls.Certificate, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.maybeReloadLocked()
	cert := p.cert
	return &cert, nil
}

// Refresh reloads the configured files when their stat signature changed. A
// failed reload keeps the previous certificate and returns the error.
func (p *PortalTLS) Refresh() error {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.lastCheck = time.Now()
	return p.reloadLocked()
}

// Run polls the configured files for changes until ctx is done.
func (p *PortalTLS) Run(ctx context.Context) {
	p.run(ctx, portalTLSReloadInterval)
}

func (p *PortalTLS) run(ctx context.Context, interval time.Duration) {
	if interval <= 0 {
		interval = portalTLSReloadInterval
	}
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			_ = p.Refresh()
		}
	}
}

func (p *PortalTLS) maybeReloadLocked() {
	now := time.Now()
	if p.minCheck > 0 && !p.lastCheck.IsZero() && now.Sub(p.lastCheck) < p.minCheck {
		return
	}
	p.lastCheck = now
	_ = p.reloadLocked()
}

func (p *PortalTLS) reloadLocked() error {
	stamp, err := portalTLSStampFiles(p.certFile, p.keyFile)
	if err != nil {
		if p.lastErr != err.Error() {
			p.lastErr = err.Error()
			p.log.Error("portal tls certificate reload failed; keeping previous certificate",
				"cert", p.certFile, "key", p.keyFile, "error", err)
		}
		return err
	}
	if p.failedSet && stamp == p.failed {
		return p.failedErr
	}
	if p.loadedOK && stamp == p.loaded {
		return nil
	}
	pair, leaf, err := loadPortalTLSPair(p.certFile, p.keyFile)
	if err != nil {
		p.failed = stamp
		p.failedSet = true
		p.failedErr = err
		p.lastErr = err.Error()
		p.log.Error("portal tls certificate reload failed; keeping previous certificate",
			"cert", p.certFile, "key", p.keyFile, "error", err)
		return err
	}
	p.cert = pair
	p.leaf = leaf
	p.loaded = stamp
	p.loadedOK = true
	p.failedSet = false
	p.failedErr = nil
	p.lastErr = ""
	p.log.Info("portal tls certificate reloaded",
		"subject", leaf.Subject.String(), "not_after", leaf.NotAfter.UTC().Format(time.RFC3339))
	return nil
}

func (p *PortalTLS) current() (tls.Certificate, *x509.Certificate) {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.cert, p.leaf
}

func loadPortalTLSPair(certFile, keyFile string) (tls.Certificate, *x509.Certificate, error) {
	pair, err := tls.LoadX509KeyPair(certFile, keyFile)
	if err != nil {
		return tls.Certificate{}, nil, err
	}
	if len(pair.Certificate) == 0 {
		return tls.Certificate{}, nil, errors.New("certificate chain is empty")
	}
	leaf, err := x509.ParseCertificate(pair.Certificate[0])
	if err != nil {
		return tls.Certificate{}, nil, fmt.Errorf("parse leaf certificate: %w", err)
	}
	pair.Leaf = leaf
	return pair, leaf, nil
}

func portalTLSStampFiles(certFile, keyFile string) (portalTLSStamp, error) {
	certInfo, err := os.Stat(certFile)
	if err != nil {
		return portalTLSStamp{}, err
	}
	keyInfo, err := os.Stat(keyFile)
	if err != nil {
		return portalTLSStamp{}, err
	}
	return portalTLSStamp{
		certMod: certInfo.ModTime(), certSize: certInfo.Size(),
		keyMod: keyInfo.ModTime(), keySize: keyInfo.Size(),
	}, nil
}

// install validates nothing further (callers validate first), atomically
// replaces both configured files with rollback, then swaps the live holder.
func (p *PortalTLS) install(pair tls.Certificate, leaf *x509.Certificate, certPEM, keyPEM []byte) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if err := p.writeFiles(certPEM, keyPEM); err != nil {
		return err
	}
	pair.Leaf = leaf
	p.cert = pair
	p.leaf = leaf
	if stamp, err := portalTLSStampFiles(p.certFile, p.keyFile); err == nil {
		p.loaded = stamp
		p.loadedOK = true
	} else {
		p.loaded = portalTLSStamp{}
		p.loadedOK = false
	}
	p.failedSet = false
	p.failedErr = nil
	p.lastErr = ""
	p.lastCheck = time.Now()
	p.log.Info("portal tls certificate updated",
		"subject", leaf.Subject.String(), "not_after", leaf.NotAfter.UTC().Format(time.RFC3339))
	return nil
}

func (p *PortalTLS) writeFiles(certPEM, keyPEM []byte) error {
	oldCert, err := os.ReadFile(p.certFile)
	certExisted := err == nil
	if err != nil && !os.IsNotExist(err) {
		return fmt.Errorf("read portal tls certificate: %w", err)
	}
	certPerm := os.FileMode(0o644)
	if info, err := os.Stat(p.certFile); err == nil && info.Mode().IsRegular() {
		certPerm = info.Mode().Perm()
	}
	keyPerm := os.FileMode(0o600)
	if info, err := os.Stat(p.keyFile); err == nil && info.Mode().IsRegular() {
		keyPerm = info.Mode().Perm()
	}
	certTmp, err := writePortalTLSFile(filepath.Dir(p.certFile), certPEM, certPerm)
	if err != nil {
		return fmt.Errorf("write portal tls certificate: %w", err)
	}
	keyTmp, err := writePortalTLSFile(filepath.Dir(p.keyFile), keyPEM, keyPerm)
	if err != nil {
		_ = os.Remove(certTmp)
		return fmt.Errorf("write portal tls key: %w", err)
	}
	rename := p.renameFile
	if rename == nil {
		rename = os.Rename
	}
	if err := rename(certTmp, p.certFile); err != nil {
		_ = os.Remove(certTmp)
		_ = os.Remove(keyTmp)
		return fmt.Errorf("replace portal tls certificate: %w", err)
	}
	if err := rename(keyTmp, p.keyFile); err != nil {
		_ = os.Remove(keyTmp)
		if restoreErr := restorePortalTLSFile(p.certFile, oldCert, certPerm, certExisted, rename); restoreErr != nil {
			return fmt.Errorf("replace portal tls key: %w (restore certificate: %v)", err, restoreErr)
		}
		return fmt.Errorf("replace portal tls key: %w", err)
	}
	return nil
}

func writePortalTLSFile(dir string, data []byte, perm os.FileMode) (string, error) {
	f, err := os.CreateTemp(dir, ".portal-tls-*")
	if err != nil {
		return "", err
	}
	name := f.Name()
	cleanup := func() {
		_ = f.Close()
		_ = os.Remove(name)
	}
	if err := f.Chmod(perm); err != nil {
		cleanup()
		return "", err
	}
	if _, err := f.Write(data); err != nil {
		cleanup()
		return "", err
	}
	if err := f.Sync(); err != nil {
		cleanup()
		return "", err
	}
	if err := f.Close(); err != nil {
		_ = os.Remove(name)
		return "", err
	}
	return name, nil
}

func restorePortalTLSFile(path string, data []byte, perm os.FileMode, existed bool, rename func(string, string) error) error {
	if !existed {
		if err := os.Remove(path); err != nil && !os.IsNotExist(err) {
			return err
		}
		return nil
	}
	tmp, err := writePortalTLSFile(filepath.Dir(path), data, perm)
	if err != nil {
		return err
	}
	if err := rename(tmp, path); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	return nil
}

func parsePortalCertChain(certPEM []byte) (*x509.Certificate, error) {
	rest := certPEM
	var leaf *x509.Certificate
	for {
		var block *pem.Block
		block, rest = pem.Decode(rest)
		if block == nil {
			break
		}
		if block.Type != "CERTIFICATE" {
			continue
		}
		cert, err := x509.ParseCertificate(block.Bytes)
		if err != nil {
			return nil, errPortalInvalidCertificate
		}
		if leaf == nil {
			leaf = cert
		}
	}
	if leaf == nil {
		return nil, errPortalInvalidCertificate
	}
	return leaf, nil
}

func validatePortalPrivateKeyPEM(keyPEM []byte) error {
	block, _ := pem.Decode(keyPEM)
	if block == nil {
		return errPortalInvalidPrivateKey
	}
	switch block.Type {
	case "RSA PRIVATE KEY":
		if _, err := x509.ParsePKCS1PrivateKey(block.Bytes); err != nil {
			return errPortalInvalidPrivateKey
		}
	case "EC PRIVATE KEY":
		if _, err := x509.ParseECPrivateKey(block.Bytes); err != nil {
			return errPortalInvalidPrivateKey
		}
	case "PRIVATE KEY":
		if _, err := x509.ParsePKCS8PrivateKey(block.Bytes); err != nil {
			return errPortalInvalidPrivateKey
		}
	default:
		return errPortalInvalidPrivateKey
	}
	return nil
}

func validatePortalPair(certPEM, keyPEM []byte, host string, loopback bool, now time.Time) (tls.Certificate, *x509.Certificate, error) {
	leaf, err := parsePortalCertChain(certPEM)
	if err != nil {
		return tls.Certificate{}, nil, err
	}
	if err := validatePortalPrivateKeyPEM(keyPEM); err != nil {
		return tls.Certificate{}, nil, err
	}
	pair, err := tls.X509KeyPair(certPEM, keyPEM)
	if err != nil {
		return tls.Certificate{}, nil, errPortalCertKeyMismatch
	}
	pair.Leaf = leaf
	if now.Before(leaf.NotBefore) {
		return tls.Certificate{}, nil, errPortalCertNotYetValid
	}
	if !now.Before(leaf.NotAfter) {
		return tls.Certificate{}, nil, errPortalCertExpired
	}
	if !loopback {
		if err := leaf.VerifyHostname(host); err != nil {
			return tls.Certificate{}, nil, fmt.Errorf("certificate does not match host %s", host)
		}
	}
	return pair, leaf, nil
}

type portalTLSCertificateInfo struct {
	Subject           string   `json:"subject"`
	Issuer            string   `json:"issuer"`
	DNSNames          []string `json:"dns_names"`
	NotBefore         string   `json:"not_before"`
	NotAfter          string   `json:"not_after"`
	FingerprintSHA256 string   `json:"fingerprint_sha256"`
	DaysRemaining     int      `json:"days_remaining"`
}

func portalTLSCertificateMetadata(leaf *x509.Certificate, now time.Time) portalTLSCertificateInfo {
	sum := sha256.Sum256(leaf.Raw)
	dnsNames := make([]string, len(leaf.DNSNames))
	copy(dnsNames, leaf.DNSNames)
	return portalTLSCertificateInfo{
		Subject:           leaf.Subject.String(),
		Issuer:            leaf.Issuer.String(),
		DNSNames:          dnsNames,
		NotBefore:         leaf.NotBefore.UTC().Format(time.RFC3339),
		NotAfter:          leaf.NotAfter.UTC().Format(time.RFC3339),
		FingerprintSHA256: hex.EncodeToString(sum[:]),
		DaysRemaining:     int(leaf.NotAfter.Sub(now.UTC()) / (24 * time.Hour)),
	}
}

type portalTLSStatusResponse struct {
	Managed     bool                      `json:"managed"`
	Reason      string                    `json:"reason,omitempty"`
	HostMatches *bool                     `json:"host_matches,omitempty"`
	Certificate *portalTLSCertificateInfo `json:"certificate,omitempty"`
}

type portalTLSPutRequest struct {
	CertPEM string `json:"cert_pem"`
	KeyPEM  string `json:"key_pem"`
}

type portalTLSPutResponse struct {
	OK          bool                     `json:"ok"`
	HostMatches bool                     `json:"host_matches"`
	Certificate portalTLSCertificateInfo `json:"certificate"`
}

const errPortalTLSNotManaged = "portal tls is not managed by controld"

func (s *server) handlePortalTLS(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		s.getPortalTLS(w, r)
	case http.MethodPut:
		s.putPortalTLS(w, r)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

func (s *server) getPortalTLS(w http.ResponseWriter, r *http.Request) {
	if s.portalTLS == nil {
		writeJSON(w, http.StatusOK, portalTLSStatusResponse{
			Managed: false,
			Reason:  "controld does not terminate TLS",
		})
		return
	}
	_, leaf := s.portalTLS.current()
	if leaf == nil {
		s.internalError(w, "portal tls certificate unavailable", errors.New("no loaded certificate"))
		return
	}
	// host_matches is documented as true for loopback requests; otherwise it
	// reports whether the served leaf certificate verifies the request host.
	hostMatches := isLoopbackHost(r.Host) || leaf.VerifyHostname(normalizeHost(r.Host)) == nil
	info := portalTLSCertificateMetadata(leaf, s.now())
	writeJSON(w, http.StatusOK, portalTLSStatusResponse{
		Managed: true, HostMatches: &hostMatches, Certificate: &info,
	})
}

func decodePortalTLSBody(w http.ResponseWriter, r *http.Request, dst any) bool {
	mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || mt != "application/json" {
		writeError(w, http.StatusUnsupportedMediaType, "content type must be application/json")
		return false
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxPortalTLSBodyBytes)
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		var tooBig *http.MaxBytesError
		if errors.As(err, &tooBig) {
			writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
			return false
		}
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return false
	}
	return true
}

func (s *server) putPortalTLS(w http.ResponseWriter, r *http.Request) {
	var req portalTLSPutRequest
	if !decodePortalTLSBody(w, r, &req) {
		return
	}
	if s.portalTLS == nil {
		writeError(w, http.StatusConflict, errPortalTLSNotManaged)
		return
	}
	host := normalizeHost(r.Host)
	loopback := isLoopbackHost(r.Host)
	now := s.now()
	pair, leaf, err := validatePortalPair([]byte(req.CertPEM), []byte(req.KeyPEM), host, loopback, now)
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	if err := s.portalTLS.install(pair, leaf, []byte(req.CertPEM), []byte(req.KeyPEM)); err != nil {
		s.internalError(w, "update portal tls certificate failed", err)
		return
	}
	hostMatches := loopback || leaf.VerifyHostname(host) == nil
	writeJSON(w, http.StatusOK, portalTLSPutResponse{
		OK:          true,
		HostMatches: hostMatches,
		Certificate: portalTLSCertificateMetadata(leaf, s.now()),
	})
}
