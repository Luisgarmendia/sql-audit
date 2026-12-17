// Package ca implements the control plane's internal certificate authority
// (ADR A9). It mints the controld server certificate and one client
// certificate per agent. The CA private key is encrypted at rest with
// AES-256-GCM under a master key and is never written in plaintext (S13).
package ca

import (
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/asn1"
	"encoding/pem"
	"errors"
	"fmt"
	"math/big"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"
	"unicode"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	certFile    = "ca.crt"
	keyFile     = "ca.key.enc"
	serverCert  = "server.crt"
	serverKey   = "server.key"
	keyAAD      = "sqlaudit-ca-key-v1"
	maxIdentity = 64
	identityURI = "sqlaudit"
)

var (
	oidKeyUsage         = asn1.ObjectIdentifier{2, 5, 29, 15}
	oidSubjectAltName   = asn1.ObjectIdentifier{2, 5, 29, 17}
	oidBasicConstraints = asn1.ObjectIdentifier{2, 5, 29, 19}
	oidExtKeyUsage      = asn1.ObjectIdentifier{2, 5, 29, 37}
	oidClientAuthEKU    = asn1.ObjectIdentifier{1, 3, 6, 1, 5, 5, 7, 3, 2}
)

// leafLifetime computes a leaf certificate's NotAfter from its issuance time.
// Each issuance path passes one explicitly so a client lifetime change cannot
// silently shorten server certificates.
type leafLifetime func(now time.Time) time.Time

func clientLeafLifetime(now time.Time) time.Time {
	return now.Add(90 * 24 * time.Hour)
}

func serverLeafLifetime(now time.Time) time.Time {
	return now.AddDate(1, 0, 0)
}

// ErrWrongMasterKey is returned when the CA key cannot be decrypted.
var ErrWrongMasterKey = errors.New("cannot decrypt CA key: wrong master key or corrupted key file")

// Recorder persists every certificate the CA issues (the registry, S2).
// *store.Store satisfies it. Every issue function takes one, so no certificate
// can be minted without being recorded.
type Recorder interface {
	RecordCertificate(ctx context.Context, c store.IssuedCert) error
}

// SerialHex is the registry form of a certificate serial: lowercase hex.
func SerialHex(cert *x509.Certificate) string { return cert.SerialNumber.Text(16) }

// CA is the internal certificate authority.
type CA struct {
	cert    *x509.Certificate
	certPEM []byte
	key     *ecdsa.PrivateKey
	now     func() time.Time
}

// LoadOrCreate loads the CA stored in dir, or creates and persists a new one
// on first run. masterKey must be 32 bytes. The key file is encrypted; a wrong
// masterKey yields ErrWrongMasterKey.
func LoadOrCreate(dir string, masterKey []byte) (*CA, error) {
	if len(masterKey) != 32 {
		return nil, fmt.Errorf("master key must be 32 bytes, got %d", len(masterKey))
	}
	certPath, keyPath := filepath.Join(dir, certFile), filepath.Join(dir, keyFile)
	_, certErr := os.Stat(certPath)
	_, keyErr := os.Stat(keyPath)
	switch {
	case certErr == nil && keyErr == nil:
		return load(certPath, keyPath, masterKey)
	case certErr == nil || keyErr == nil:
		// Never regenerate over half of an existing CA: that would silently
		// invalidate every issued agent certificate.
		return nil, fmt.Errorf("incomplete CA state in %s: need both %s and %s", dir, certFile, keyFile)
	case errors.Is(certErr, os.ErrNotExist) && errors.Is(keyErr, os.ErrNotExist):
		return create(dir, certPath, keyPath, masterKey)
	default:
		return nil, fmt.Errorf("stat CA files: %w", errors.Join(certErr, keyErr))
	}
}

func create(dir, certPath, keyPath string, masterKey []byte) (*CA, error) {
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return nil, fmt.Errorf("generate CA key: %w", err)
	}
	serial, err := newSerial()
	if err != nil {
		return nil, err
	}
	now := time.Now()
	tmpl := &x509.Certificate{
		SerialNumber:          serial,
		Subject:               pkix.Name{CommonName: "SQL Audit Internal CA", Organization: []string{"SQL Audit"}},
		NotBefore:             now.Add(-5 * time.Minute),
		NotAfter:              now.AddDate(10, 0, 0),
		KeyUsage:              x509.KeyUsageCertSign | x509.KeyUsageCRLSign,
		BasicConstraintsValid: true,
		IsCA:                  true,
		MaxPathLen:            0,
		MaxPathLenZero:        true,
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
	if err != nil {
		return nil, fmt.Errorf("create CA certificate: %w", err)
	}
	cert, err := x509.ParseCertificate(der)
	if err != nil {
		return nil, fmt.Errorf("parse CA certificate: %w", err)
	}
	keyDER, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		return nil, fmt.Errorf("marshal CA key: %w", err)
	}
	sealed, err := seal(masterKey, keyDER)
	clear(keyDER)
	if err != nil {
		return nil, err
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return nil, fmt.Errorf("create CA dir: %w", err)
	}
	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
	// Key first: a crash between the writes leaves an "incomplete" state that
	// is reported, rather than a certificate without a key.
	if err := writeFile(keyPath, sealed, 0o600); err != nil {
		return nil, err
	}
	if err := writeFile(certPath, certPEM, 0o644); err != nil {
		return nil, err
	}
	return &CA{cert: cert, certPEM: certPEM, key: key, now: time.Now}, nil
}

func load(certPath, keyPath string, masterKey []byte) (*CA, error) {
	certPEM, err := os.ReadFile(certPath)
	if err != nil {
		return nil, fmt.Errorf("read CA certificate: %w", err)
	}
	block, _ := pem.Decode(certPEM)
	if block == nil || block.Type != "CERTIFICATE" {
		return nil, errors.New("CA certificate file is not a PEM certificate")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("parse CA certificate: %w", err)
	}
	sealed, err := os.ReadFile(keyPath)
	if err != nil {
		return nil, fmt.Errorf("read CA key: %w", err)
	}
	keyDER, err := open(masterKey, sealed)
	if err != nil {
		return nil, err
	}
	defer clear(keyDER)
	parsed, err := x509.ParsePKCS8PrivateKey(keyDER)
	if err != nil {
		return nil, fmt.Errorf("parse CA key: %w", err)
	}
	key, ok := parsed.(*ecdsa.PrivateKey)
	if !ok {
		return nil, errors.New("CA key is not an ECDSA key")
	}
	if !key.PublicKey.Equal(cert.PublicKey) {
		return nil, errors.New("CA key does not match CA certificate")
	}
	return &CA{cert: cert, certPEM: certPEM, key: key, now: time.Now}, nil
}

// CertPEM returns the CA certificate in PEM form, for distribution to agents.
func (c *CA) CertPEM() []byte { return append([]byte(nil), c.certPEM...) }

// IssueServerCert mints a server-auth certificate valid for the given DNS
// names and IP addresses.
func (c *CA) IssueServerCert(ctx context.Context, rec Recorder, hosts []string) (certPEM, keyPEM []byte, err error) {
	tmpl := &x509.Certificate{
		Subject:     pkix.Name{CommonName: "controld"},
		KeyUsage:    x509.KeyUsageDigitalSignature,
		ExtKeyUsage: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
	}
	dns, ips, err := parseHosts(hosts)
	if err != nil {
		return nil, nil, err
	}
	tmpl.DNSNames, tmpl.IPAddresses = dns, ips
	return c.issue(ctx, rec, tmpl, store.CertKindServer, strings.Join(hosts, ","), serverLeafLifetime)
}

// IssueClientCert mints a client-auth certificate whose subject CN and a URI
// SAN carry identity (the agent/instance id). Use ClientIdentity to read it
// back.
func (c *CA) IssueClientCert(ctx context.Context, rec Recorder, identity string) (certPEM, keyPEM []byte, err error) {
	if err := validateIdentity(identity); err != nil {
		return nil, nil, err
	}
	return c.issue(ctx, rec, clientCertTemplate(identity), store.CertKindClient, identity, clientLeafLifetime)
}

// IssueClientCertFromCSR mints a client-auth certificate for the public key in
// csrPEM for identity. It validates the CSR signature and extensions, requires
// an ECDSA P-256 key, and requires the CSR subject identity to equal identity.
// The certificate subject is always built from identity, never copied from the
// CSR. Only the certificate and the CA chain are returned; no private key is
// generated or returned.
func (c *CA) IssueClientCertFromCSR(ctx context.Context, rec Recorder, identity string, csrPEM []byte) (certPEM, chainPEM []byte, err error) {
	if rec == nil {
		return nil, nil, errors.New("certificate recorder is required")
	}
	if err := validateIdentity(identity); err != nil {
		return nil, nil, err
	}
	csr, err := parseClientCSR(csrPEM, identity)
	if err != nil {
		return nil, nil, err
	}
	certPEM, err = c.signAndRecord(ctx, rec, clientCertTemplate(identity), csr.PublicKey, store.CertKindClient, identity, clientLeafLifetime)
	if err != nil {
		return nil, nil, err
	}
	return certPEM, c.CertPEM(), nil
}

func clientCertTemplate(identity string) *x509.Certificate {
	return &x509.Certificate{
		Subject:     pkix.Name{CommonName: identity},
		URIs:        []*url.URL{identityURL(identity)},
		KeyUsage:    x509.KeyUsageDigitalSignature,
		ExtKeyUsage: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth},
	}
}

func parseClientCSR(data []byte, identity string) (*x509.CertificateRequest, error) {
	der := data
	if block, _ := pem.Decode(data); block != nil {
		if block.Type != "CERTIFICATE REQUEST" && block.Type != "NEW CERTIFICATE REQUEST" {
			return nil, fmt.Errorf("CSR PEM block is %q, want CERTIFICATE REQUEST", block.Type)
		}
		der = block.Bytes
	}
	csr, err := x509.ParseCertificateRequest(der)
	if err != nil {
		return nil, fmt.Errorf("parse certificate request: %w", err)
	}
	if err := csr.CheckSignature(); err != nil {
		return nil, fmt.Errorf("verify certificate request signature: %w", err)
	}
	pub, ok := csr.PublicKey.(*ecdsa.PublicKey)
	if !ok {
		return nil, errors.New("certificate request public key must be ECDSA P-256")
	}
	if pub.Curve != elliptic.P256() {
		return nil, errors.New("certificate request public key must use P-256")
	}
	if csr.Subject.CommonName != identity {
		return nil, errors.New("certificate request subject identity does not match authenticated identity")
	}
	if err := validateCSRExtensions(csr, identity); err != nil {
		return nil, err
	}
	return csr, nil
}

func validateCSRExtensions(csr *x509.CertificateRequest, identity string) error {
	for _, ext := range csr.Extensions {
		switch {
		case ext.Id.Equal(oidBasicConstraints):
			return errors.New("certificate request must not request basic constraints")
		case ext.Id.Equal(oidSubjectAltName):
			if err := validateCSRSAN(csr, identity); err != nil {
				return err
			}
		case ext.Id.Equal(oidKeyUsage):
			if err := validateCSRKeyUsage(ext.Value); err != nil {
				return err
			}
		case ext.Id.Equal(oidExtKeyUsage):
			if err := validateCSRExtKeyUsage(ext.Value); err != nil {
				return err
			}
		default:
			return fmt.Errorf("certificate request contains unexpected extension %s", ext.Id)
		}
	}
	return nil
}

func validateCSRSAN(csr *x509.CertificateRequest, identity string) error {
	if len(csr.DNSNames) > 0 || len(csr.EmailAddresses) > 0 || len(csr.IPAddresses) > 0 {
		return errors.New("certificate request subject alternative name must contain only the identity URI")
	}
	if len(csr.URIs) != 1 || csr.URIs[0].String() != identityURL(identity).String() {
		return errors.New("certificate request subject alternative name does not match authenticated identity")
	}
	return nil
}

func validateCSRKeyUsage(der []byte) error {
	var bits asn1.BitString
	rest, err := asn1.Unmarshal(der, &bits)
	if err != nil || len(rest) != 0 {
		return errors.New("certificate request has malformed key usage extension")
	}
	if bits.BitLength == 0 || bits.At(0) == 0 {
		return errors.New("certificate request key usage must be digitalSignature")
	}
	for i := 1; i < bits.BitLength; i++ {
		if bits.At(i) != 0 {
			return errors.New("certificate request key usage requests unsupported usage")
		}
	}
	return nil
}

func validateCSRExtKeyUsage(der []byte) error {
	var oids []asn1.ObjectIdentifier
	rest, err := asn1.Unmarshal(der, &oids)
	if err != nil || len(rest) != 0 || len(oids) != 1 || !oids[0].Equal(oidClientAuthEKU) {
		return errors.New("certificate request extended key usage must be clientAuth only")
	}
	return nil
}

// ClientIdentity returns the agent identity of a client certificate. It fails
// when the subject CN and the identity SAN are missing or disagree.
func ClientIdentity(cert *x509.Certificate) (string, error) {
	cn := cert.Subject.CommonName
	if cn == "" {
		return "", errors.New("certificate has no common name")
	}
	want := identityURL(cn).String()
	for _, u := range cert.URIs {
		if u.String() == want {
			return cn, nil
		}
	}
	return "", errors.New("certificate identity SAN missing or does not match common name")
}

func identityURL(identity string) *url.URL {
	return &url.URL{Scheme: identityURI, Host: "agent", Path: "/" + identity}
}

func validateIdentity(id string) error {
	if strings.TrimSpace(id) != id || id == "" {
		return errors.New("identity must be non-empty without surrounding whitespace")
	}
	if len(id) > maxIdentity {
		return fmt.Errorf("identity longer than %d bytes", maxIdentity)
	}
	for _, r := range id {
		if unicode.IsControl(r) || r == '/' || r == '?' || r == '#' || r == '%' {
			return errors.New("identity contains forbidden characters")
		}
	}
	return nil
}

// issue mints and signs a certificate and records it in the registry before
// returning it: when recording fails nothing is returned.
func (c *CA) issue(ctx context.Context, rec Recorder, tmpl *x509.Certificate, kind, identity string, lifetime leafLifetime) (certPEM, keyPEM []byte, err error) {
	if rec == nil {
		return nil, nil, errors.New("certificate recorder is required")
	}
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return nil, nil, fmt.Errorf("generate key: %w", err)
	}
	keyDER, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		return nil, nil, fmt.Errorf("marshal key: %w", err)
	}
	defer clear(keyDER)
	certPEM, err = c.signAndRecord(ctx, rec, tmpl, &key.PublicKey, kind, identity, lifetime)
	if err != nil {
		return nil, nil, err
	}
	keyPEM = pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: keyDER})
	return certPEM, keyPEM, nil
}

// signAndRecord mints and signs a certificate for pub, then records it in the
// registry before returning its PEM: when recording fails nothing is returned.
func (c *CA) signAndRecord(ctx context.Context, rec Recorder, tmpl *x509.Certificate, pub any, kind, identity string, lifetime leafLifetime) (certPEM []byte, err error) {
	if rec == nil {
		return nil, errors.New("certificate recorder is required")
	}
	if tmpl.SerialNumber, err = newSerial(); err != nil {
		return nil, err
	}
	now := c.now()
	tmpl.NotBefore = now.Add(-5 * time.Minute)
	tmpl.NotAfter = lifetime(now)
	tmpl.BasicConstraintsValid = true
	der, err := x509.CreateCertificate(rand.Reader, tmpl, c.cert, pub, c.key)
	if err != nil {
		return nil, fmt.Errorf("sign certificate: %w", err)
	}
	// Record the validity as encoded in the certificate (whole seconds).
	leaf, err := x509.ParseCertificate(der)
	if err != nil {
		return nil, fmt.Errorf("parse issued certificate: %w", err)
	}
	if err := rec.RecordCertificate(ctx, store.IssuedCert{
		Serial: SerialHex(leaf), Kind: kind, Identity: identity,
		NotBefore: leaf.NotBefore, NotAfter: leaf.NotAfter, IssuedAt: now,
	}); err != nil {
		return nil, fmt.Errorf("record certificate: %w", err)
	}
	return pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}), nil
}

// renameFile and removeFile are filesystem seams so tests can inject failures.
var (
	renameFile = os.Rename
	removeFile = os.Remove
)

// WriteAgentFiles issues a client certificate for identity and writes
// client.crt, client.key (mode 0600) and ca.crt into outDir, the files a
// prepared agent needs. It refuses to overwrite existing files.
//
// The install is all-or-nothing: every file is staged under a temporary name
// and synced, then renamed into place; if a rename fails the ones already
// renamed are removed. Only when all three are in place is the certificate
// recorded (which clears the instance's revoked state); if recording fails the
// installed files are removed again. A registered certificate therefore always
// has its delivered key, and a failure leaves nothing behind, so a retry is not
// blocked by the "already exists" check. If a rollback itself fails, the
// returned error names the paths left behind.
func (c *CA) WriteAgentFiles(ctx context.Context, rec Recorder, identity, outDir string) (err error) {
	names := []string{"client.crt", "client.key", "ca.crt"}
	for _, n := range names {
		if _, err := os.Stat(filepath.Join(outDir, n)); err == nil {
			return fmt.Errorf("%s already exists in %s", n, outDir)
		}
	}
	// Mint without recording; the real recorder runs after installing.
	var issued store.IssuedCert
	certPEM, keyPEM, err := c.IssueClientCert(ctx, recorderFunc(func(_ context.Context, ic store.IssuedCert) error {
		issued = ic
		return nil
	}), identity)
	if err != nil {
		return err
	}
	defer clear(keyPEM)
	if rec == nil {
		return errors.New("certificate recorder is required")
	}
	if err := os.MkdirAll(outDir, 0o700); err != nil {
		return fmt.Errorf("create output dir: %w", err)
	}
	files := []struct {
		name string
		data []byte
		mode os.FileMode
	}{
		{"client.key", keyPEM, 0o600},
		{"client.crt", certPEM, 0o644},
		{"ca.crt", c.certPEM, 0o644},
	}
	staged := make([]string, 0, len(files))
	defer func() {
		for _, tmp := range staged {
			_ = removeFile(tmp) // no-op for those already renamed
		}
	}()
	for _, f := range files {
		tmp, err := stageFile(filepath.Join(outDir, f.name), f.data, f.mode)
		if err != nil {
			return err
		}
		staged = append(staged, tmp)
	}
	installed := make([]string, 0, len(files))
	for i, f := range files {
		dst := filepath.Join(outDir, f.name)
		if err := renameFile(staged[i], dst); err != nil {
			return rollback(installed, fmt.Errorf("install %s: %w", f.name, err))
		}
		installed = append(installed, dst)
	}
	if err := rec.RecordCertificate(ctx, issued); err != nil {
		return rollback(installed, fmt.Errorf("record certificate: %w", err))
	}
	return nil
}

// rollback removes the installed files and returns cause; when a file cannot
// be removed the error also names the leftover paths.
func rollback(installed []string, cause error) error {
	var left []string
	for _, p := range installed {
		if err := removeFile(p); err != nil && !errors.Is(err, os.ErrNotExist) {
			left = append(left, p)
		}
	}
	if len(left) > 0 {
		return fmt.Errorf("%w (rollback failed, remove manually: %s)", cause, strings.Join(left, ", "))
	}
	return cause
}

// recorderFunc adapts a function to Recorder.
type recorderFunc func(ctx context.Context, c store.IssuedCert) error

func (f recorderFunc) RecordCertificate(ctx context.Context, c store.IssuedCert) error {
	return f(ctx, c)
}

func newSerial() (*big.Int, error) {
	s, err := rand.Int(rand.Reader, new(big.Int).Lsh(big.NewInt(1), 127))
	if err != nil {
		return nil, fmt.Errorf("generate serial: %w", err)
	}
	return s.Add(s, big.NewInt(1)), nil
}

// seal encrypts plaintext with AES-256-GCM; output is nonce || ciphertext.
func seal(masterKey, plaintext []byte) ([]byte, error) {
	gcm, err := newGCM(masterKey)
	if err != nil {
		return nil, err
	}
	nonce := make([]byte, gcm.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return nil, fmt.Errorf("generate nonce: %w", err)
	}
	return gcm.Seal(nonce, nonce, plaintext, []byte(keyAAD)), nil
}

func open(masterKey, sealed []byte) ([]byte, error) {
	gcm, err := newGCM(masterKey)
	if err != nil {
		return nil, err
	}
	if len(sealed) < gcm.NonceSize() {
		return nil, ErrWrongMasterKey
	}
	nonce, ct := sealed[:gcm.NonceSize()], sealed[gcm.NonceSize():]
	pt, err := gcm.Open(nil, nonce, ct, []byte(keyAAD))
	if err != nil {
		return nil, ErrWrongMasterKey
	}
	return pt, nil
}

func newGCM(masterKey []byte) (cipher.AEAD, error) {
	blk, err := aes.NewCipher(masterKey)
	if err != nil {
		return nil, fmt.Errorf("init cipher: %w", err)
	}
	return cipher.NewGCM(blk)
}

// writeFile writes atomically (temp file + rename) with the given mode.
func writeFile(path string, data []byte, mode os.FileMode) error {
	name, err := stageFile(path, data, mode)
	if err != nil {
		return err
	}
	if err := os.Rename(name, path); err != nil {
		_ = os.Remove(name)
		return fmt.Errorf("install %s: %w", path, err)
	}
	return nil
}

// stageFile writes data to a synced temporary file next to path with the given
// mode and returns its name; the caller renames it into place or removes it.
func stageFile(path string, data []byte, mode os.FileMode) (string, error) {
	tmp, err := os.CreateTemp(filepath.Dir(path), filepath.Base(path)+".tmp*")
	if err != nil {
		return "", fmt.Errorf("create temp file: %w", err)
	}
	name := tmp.Name()
	fail := func(err error) (string, error) {
		_ = tmp.Close()
		_ = os.Remove(name)
		return "", err
	}
	if err := tmp.Chmod(mode); err != nil {
		return fail(fmt.Errorf("chmod %s: %w", path, err))
	}
	if _, err := tmp.Write(data); err != nil {
		return fail(fmt.Errorf("write %s: %w", path, err))
	}
	if err := tmp.Sync(); err != nil {
		return fail(fmt.Errorf("sync %s: %w", path, err))
	}
	if err := tmp.Close(); err != nil {
		_ = os.Remove(name)
		return "", fmt.Errorf("close %s: %w", path, err)
	}
	return name, nil
}
