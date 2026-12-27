package api

import (
	"bytes"
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/hex"
	"encoding/pem"
	"errors"
	"io"
	"log/slog"
	"math/big"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func portalInternalPair(t *testing.T, cn string, notBefore, notAfter time.Time, serial int64) ([]byte, []byte, string) {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	tmpl := &x509.Certificate{
		SerialNumber: big.NewInt(serial),
		Subject:      pkix.Name{CommonName: cn},
		NotBefore:    notBefore.UTC(),
		NotAfter:     notAfter.UTC(),
		KeyUsage:     x509.KeyUsageDigitalSignature | x509.KeyUsageKeyEncipherment,
		ExtKeyUsage:  []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
		DNSNames:     []string{cn},
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
	if err != nil {
		t.Fatalf("create certificate: %v", err)
	}
	keyDER, err := x509.MarshalECPrivateKey(key)
	if err != nil {
		t.Fatalf("marshal key: %v", err)
	}
	sum := sha256.Sum256(der)
	fp := hex.EncodeToString(sum[:])
	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
	keyPEM := pem.EncodeToMemory(&pem.Block{Type: "EC PRIVATE KEY", Bytes: keyDER})
	return certPEM, keyPEM, fp
}

func portalInternalWrite(t *testing.T, certFile, keyFile string, certPEM, keyPEM []byte, mod time.Time) {
	t.Helper()
	if err := os.WriteFile(certFile, certPEM, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(keyFile, keyPEM, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(certFile, mod, mod); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(keyFile, mod, mod); err != nil {
		t.Fatal(err)
	}
}

func portalInternalCurrentFP(t *testing.T, p *PortalTLS) string {
	t.Helper()
	cert, leaf := p.current()
	if leaf == nil || len(cert.Certificate) == 0 {
		t.Fatal("portal tls holder has no current certificate")
	}
	sum := sha256.Sum256(leaf.Raw)
	return hex.EncodeToString(sum[:])
}

func TestPortalTLSInstallRollbackKeepsOldFilesAndCertificate(t *testing.T) {
	dir := t.TempDir()
	certFile := filepath.Join(dir, "portal.crt")
	keyFile := filepath.Join(dir, "portal.key")
	now := time.Now().UTC()
	cert1, key1, fp1 := portalInternalPair(t, "one.example.test", now.Add(-time.Hour), now.Add(time.Hour), 1)
	cert2, key2, _ := portalInternalPair(t, "two.example.test", now.Add(-time.Hour), now.Add(time.Hour), 2)
	portalInternalWrite(t, certFile, keyFile, cert1, key1, now)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	p, err := NewPortalTLS(certFile, keyFile, log)
	if err != nil {
		t.Fatalf("NewPortalTLS: %v", err)
	}
	oldCert, err := os.ReadFile(certFile)
	if err != nil {
		t.Fatal(err)
	}
	oldKey, err := os.ReadFile(keyFile)
	if err != nil {
		t.Fatal(err)
	}
	pair, leaf, err := validatePortalPair(cert2, key2, "127.0.0.1", true, now)
	if err != nil {
		t.Fatalf("validate replacement pair: %v", err)
	}
	p.renameFile = func(oldpath, newpath string) error {
		if newpath == keyFile {
			return errors.New("injected key rename failure")
		}
		return os.Rename(oldpath, newpath)
	}
	if err := p.install(pair, leaf, cert2, key2); err == nil {
		t.Fatal("install succeeded despite injected key rename failure")
	}
	gotCert, err := os.ReadFile(certFile)
	if err != nil {
		t.Fatal(err)
	}
	gotKey, err := os.ReadFile(keyFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(gotCert, oldCert) || !bytes.Equal(gotKey, oldKey) {
		t.Fatal("failed install did not preserve old certificate and key files")
	}
	if got := portalInternalCurrentFP(t, p); got != fp1 {
		t.Fatalf("live certificate changed after failed install: %s, want %s", got, fp1)
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 2 {
		t.Fatalf("leftover temporary files after rollback: %v", entries)
	}
}

func TestPortalTLSHandshakeThrottleAndBackgroundReload(t *testing.T) {
	dir := t.TempDir()
	certFile := filepath.Join(dir, "portal.crt")
	keyFile := filepath.Join(dir, "portal.key")
	now := time.Now().UTC()
	cert1, key1, fp1 := portalInternalPair(t, "one.example.test", now.Add(-time.Hour), now.Add(time.Hour), 1)
	cert2, key2, fp2 := portalInternalPair(t, "two-longer.example.test", now.Add(-time.Hour), now.Add(2*time.Hour), 2)
	cert3, key3, fp3 := portalInternalPair(t, "three-even-longer.example.test", now.Add(-time.Hour), now.Add(3*time.Hour), 3)
	portalInternalWrite(t, certFile, keyFile, cert1, key1, now)
	p, err := NewPortalTLS(certFile, keyFile, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err != nil {
		t.Fatalf("NewPortalTLS: %v", err)
	}
	if got := portalInternalCurrentFP(t, p); got != fp1 {
		t.Fatalf("initial fingerprint = %s, want %s", got, fp1)
	}

	// Handshake checks are throttled to at most once per minCheck.
	p.minCheck = time.Hour
	portalInternalWrite(t, certFile, keyFile, cert2, key2, now.Add(time.Second))
	if _, err := p.GetCertificate(&tls.ClientHelloInfo{}); err != nil {
		t.Fatalf("GetCertificate throttled: %v", err)
	}
	if got := portalInternalCurrentFP(t, p); got != fp1 {
		t.Fatalf("throttled handshake reloaded too early: %s, want %s", got, fp1)
	}
	p.minCheck = 0
	if _, err := p.GetCertificate(&tls.ClientHelloInfo{}); err != nil {
		t.Fatalf("GetCertificate reload: %v", err)
	}
	if got := portalInternalCurrentFP(t, p); got != fp2 {
		t.Fatalf("handshake did not reload after throttle window: %s, want %s", got, fp2)
	}

	// Background polling picks up a file change without any handshake.
	p.minCheck = time.Hour
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		p.run(ctx, 2*time.Millisecond)
	}()
	portalInternalWrite(t, certFile, keyFile, cert3, key3, now.Add(2*time.Second))
	deadline := time.Now().Add(3 * time.Second)
	for portalInternalCurrentFP(t, p) != fp3 {
		if time.Now().After(deadline) {
			cancel()
			<-done
			t.Fatal("background poll did not reload the certificate")
		}
		time.Sleep(10 * time.Millisecond)
	}
	cancel()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("background poll did not stop after context cancellation")
	}
}
