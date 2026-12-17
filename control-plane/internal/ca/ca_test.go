package ca

import (
	"bytes"
	"context"
	"crypto/rand"
	"crypto/x509"
	"encoding/pem"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func newKey(t *testing.T) []byte {
	t.Helper()
	k := make([]byte, 32)
	if _, err := rand.Read(k); err != nil {
		t.Fatal(err)
	}
	return k
}

func parse(t *testing.T, certPEM []byte) *x509.Certificate {
	t.Helper()
	b, _ := pem.Decode(certPEM)
	if b == nil || b.Type != "CERTIFICATE" {
		t.Fatal("no certificate pem block")
	}
	c, err := x509.ParseCertificate(b.Bytes)
	if err != nil {
		t.Fatal(err)
	}
	return c
}

func pool(t *testing.T, c *CA) *x509.CertPool {
	t.Helper()
	p := x509.NewCertPool()
	if !p.AppendCertsFromPEM(c.CertPEM()) {
		t.Fatal("bad ca pem")
	}
	return p
}

func newCA(t *testing.T) *CA {
	t.Helper()
	c, err := LoadOrCreate(t.TempDir(), newKey(t))
	if err != nil {
		t.Fatal(err)
	}
	return c
}

func TestLoadOrCreateIdempotentAndEncrypted(t *testing.T) {
	dir, key := t.TempDir(), newKey(t)
	c1, err := LoadOrCreate(dir, key)
	if err != nil {
		t.Fatal(err)
	}
	c2, err := LoadOrCreate(dir, key)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(c1.CertPEM(), c2.CertPEM()) {
		t.Fatal("CA certificate changed across runs")
	}
	// A cert issued after reload must chain to the original CA.
	certPEM, _, err := c2.IssueClientCert(context.Background(), &memRec{}, "a1")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := parse(t, certPEM).Verify(x509.VerifyOptions{Roots: pool(t, c1), KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth}}); err != nil {
		t.Fatalf("reloaded CA cert does not chain: %v", err)
	}
	entries, _ := os.ReadDir(dir)
	if len(entries) == 0 {
		t.Fatal("nothing persisted")
	}
	for _, e := range entries {
		data, err := os.ReadFile(filepath.Join(dir, e.Name()))
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(data), "PRIVATE KEY") {
			t.Fatalf("%s contains a plaintext private key block", e.Name())
		}
	}
}

func TestLoadOrCreateWrongKey(t *testing.T) {
	dir := t.TempDir()
	if _, err := LoadOrCreate(dir, newKey(t)); err != nil {
		t.Fatal(err)
	}
	_, err := LoadOrCreate(dir, newKey(t))
	if err == nil || !strings.Contains(err.Error(), "master key") {
		t.Fatalf("want clear master key error, got %v", err)
	}
}

func TestLoadOrCreateRejectsBadMasterKey(t *testing.T) {
	for _, k := range [][]byte{nil, make([]byte, 16), make([]byte, 33)} {
		dir := t.TempDir()
		if _, err := LoadOrCreate(dir, k); err == nil {
			t.Fatalf("len %d accepted", len(k))
		}
		if entries, _ := os.ReadDir(dir); len(entries) != 0 {
			t.Fatal("rejected key left files behind")
		}
	}
}

func TestLoadOrCreatePartialStateFails(t *testing.T) {
	dir, key := t.TempDir(), newKey(t)
	if _, err := LoadOrCreate(dir, key); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(filepath.Join(dir, "ca.key.enc")); err != nil {
		t.Fatal(err)
	}
	if _, err := LoadOrCreate(dir, key); err == nil {
		t.Fatal("must not regenerate a CA over an existing certificate")
	}
}

func TestEncryptedKeyFilePermissions(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("posix permission bits not meaningful on windows")
	}
	dir := t.TempDir()
	if _, err := LoadOrCreate(dir, newKey(t)); err != nil {
		t.Fatal(err)
	}
	fi, err := os.Stat(filepath.Join(dir, "ca.key.enc"))
	if err != nil {
		t.Fatal(err)
	}
	if p := fi.Mode().Perm(); p&0o077 != 0 {
		t.Fatalf("encrypted key file mode %v too open", p)
	}
}

func TestIssueServerCert(t *testing.T) {
	c := newCA(t)
	certPEM, keyPEM, err := c.IssueServerCert(context.Background(), &memRec{}, []string{"controld.local", "127.0.0.1"})
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Contains(keyPEM, []byte("PRIVATE KEY")) {
		t.Fatal("no key pem returned")
	}
	cert := parse(t, certPEM)
	for _, name := range []string{"controld.local", "127.0.0.1"} {
		if _, err := cert.Verify(x509.VerifyOptions{Roots: pool(t, c), DNSName: name, KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth}}); err != nil {
			t.Fatalf("verify %s: %v", name, err)
		}
	}
	if len(cert.IPAddresses) != 1 || !cert.IPAddresses[0].Equal(net.ParseIP("127.0.0.1")) {
		t.Fatalf("ip sans = %v", cert.IPAddresses)
	}
	if len(cert.DNSNames) != 1 || cert.DNSNames[0] != "controld.local" {
		t.Fatalf("dns sans = %v", cert.DNSNames)
	}
	if _, err := cert.Verify(x509.VerifyOptions{Roots: pool(t, c), KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth}}); err == nil {
		t.Fatal("server cert must not verify for client auth")
	}
	if cert.IsCA {
		t.Fatal("leaf must not be a CA")
	}
	if _, _, err := c.IssueServerCert(context.Background(), &memRec{}, nil); err == nil {
		t.Fatal("no hosts must be rejected")
	}
}

func TestIssueClientCert(t *testing.T) {
	c := newCA(t)
	certPEM, keyPEM, err := c.IssueClientCert(context.Background(), &memRec{}, "agent-01")
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Contains(keyPEM, []byte("PRIVATE KEY")) {
		t.Fatal("no key pem returned")
	}
	cert := parse(t, certPEM)
	if _, err := cert.Verify(x509.VerifyOptions{Roots: pool(t, c), KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth}}); err != nil {
		t.Fatal(err)
	}
	if _, err := cert.Verify(x509.VerifyOptions{Roots: pool(t, c), KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth}}); err == nil {
		t.Fatal("client cert must not verify for server auth")
	}
	id, err := ClientIdentity(cert)
	if err != nil || id != "agent-01" {
		t.Fatalf("identity = %q, %v", id, err)
	}
	if cert.Subject.CommonName != "agent-01" {
		t.Fatalf("cn = %q", cert.Subject.CommonName)
	}

	// A cert from a different CA does not verify against this one.
	oPEM, _, err := newCA(t).IssueClientCert(context.Background(), &memRec{}, "agent-01")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := parse(t, oPEM).Verify(x509.VerifyOptions{Roots: pool(t, c), KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth}}); err == nil {
		t.Fatal("foreign cert verified")
	}
}

func TestIssueClientCertRejectsBadIdentity(t *testing.T) {
	c := newCA(t)
	for _, id := range []string{"", "  ", "a\nb", strings.Repeat("x", 65)} {
		if _, _, err := c.IssueClientCert(context.Background(), &memRec{}, id); err == nil {
			t.Fatalf("identity %q accepted", id)
		}
	}
}

func TestWriteAgentFiles(t *testing.T) {
	c := newCA(t)
	out := filepath.Join(t.TempDir(), "agent")
	if err := c.WriteAgentFiles(context.Background(), &memRec{}, "demo", out); err != nil {
		t.Fatal(err)
	}
	crt, err := os.ReadFile(filepath.Join(out, "client.crt"))
	if err != nil {
		t.Fatal(err)
	}
	caPEM, err := os.ReadFile(filepath.Join(out, "ca.crt"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(out, "client.key")); err != nil {
		t.Fatal(err)
	}
	roots := x509.NewCertPool()
	if !roots.AppendCertsFromPEM(caPEM) {
		t.Fatal("bad ca.crt")
	}
	cert := parse(t, crt)
	if _, err := cert.Verify(x509.VerifyOptions{Roots: roots, KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth}}); err != nil {
		t.Fatal(err)
	}
	before := crt
	if err := c.WriteAgentFiles(context.Background(), &memRec{}, "demo", out); err == nil {
		t.Fatal("overwrite must be refused")
	}
	after, _ := os.ReadFile(filepath.Join(out, "client.crt"))
	if !bytes.Equal(before, after) {
		t.Fatal("refused write changed existing files")
	}
	if err := c.WriteAgentFiles(context.Background(), &memRec{}, "bad id\n", filepath.Join(t.TempDir(), "x")); err == nil {
		t.Fatal("bad identity accepted")
	}
}

func TestEnsureServerCert(t *testing.T) {
	dir := t.TempDir()
	c, err := LoadOrCreate(dir, newKey(t))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.EnsureServerCert(context.Background(), &memRec{}, dir, []string{"localhost", "127.0.0.1"}); err != nil {
		t.Fatal(err)
	}
	first, err := os.ReadFile(filepath.Join(dir, "server.crt"))
	if err != nil {
		t.Fatal(err)
	}
	if err := c.EnsureServerCert(context.Background(), &memRec{}, dir, []string{"127.0.0.1", "LOCALHOST"}); err != nil {
		t.Fatal(err)
	}
	second, _ := os.ReadFile(filepath.Join(dir, "server.crt"))
	if !bytes.Equal(first, second) {
		t.Fatal("existing server cert was replaced")
	}
}
