package api_test

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/json"
	"encoding/pem"
	"io"
	"log/slog"
	"math/big"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

func writeSelfSignedPair(t *testing.T) (string, string) {
	t.Helper()
	dir := t.TempDir()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	tmpl := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		Subject:      pkix.Name{CommonName: "sql-audit-test"},
		NotBefore:    time.Now().Add(-time.Hour),
		NotAfter:     time.Now().Add(24 * time.Hour),
		KeyUsage:     x509.KeyUsageDigitalSignature | x509.KeyUsageKeyEncipherment,
		ExtKeyUsage:  []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
		DNSNames:     []string{"localhost", "sql-audit.corp.local"},
		IPAddresses:  []net.IP{net.ParseIP("127.0.0.1"), net.ParseIP("::1")},
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
	if err != nil {
		t.Fatalf("create certificate: %v", err)
	}
	certPath := filepath.Join(dir, "http.crt")
	keyPath := filepath.Join(dir, "http.key")
	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
	keyDER, err := x509.MarshalECPrivateKey(key)
	if err != nil {
		t.Fatalf("marshal key: %v", err)
	}
	keyPEM := pem.EncodeToMemory(&pem.Block{Type: "EC PRIVATE KEY", Bytes: keyDER})
	if err := os.WriteFile(certPath, certPEM, 0o600); err != nil {
		t.Fatalf("write cert: %v", err)
	}
	if err := os.WriteFile(keyPath, keyPEM, 0o600); err != nil {
		t.Fatalf("write key: %v", err)
	}
	return certPath, keyPath
}

func TestHTTPSServesAPIWithHSTSAndHostAllowlist(t *testing.T) {
	certFile, keyFile := writeSelfSignedPair(t)
	tlsCfg, err := api.LoadHTTPTLSConfig(certFile, keyFile)
	if err != nil {
		t.Fatalf("LoadHTTPTLSConfig: %v", err)
	}
	if tlsCfg.MinVersion != tls.VersionTLS12 {
		t.Fatalf("MinVersion = %x, want TLS 1.2 (%x)", tlsCfg.MinVersion, tls.VersionTLS12)
	}
	if len(tlsCfg.Certificates) != 1 {
		t.Fatalf("certificates = %d, want 1", len(tlsCfg.Certificates))
	}
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken,
		api.WithAllowedHTTPHosts("SQL-Audit.Corp.Local:8443", "ctl.example"))
	srv := httptest.NewUnstartedServer(h)
	srv.TLS = tlsCfg
	srv.StartTLS()
	t.Cleanup(srv.Close)
	client := &http.Client{Transport: &http.Transport{TLSClientConfig: &tls.Config{InsecureSkipVerify: true}}}

	do := func(t *testing.T, host, target string, token bool) (*http.Response, []byte) {
		t.Helper()
		req, err := http.NewRequest(http.MethodGet, srv.URL+target, nil)
		if err != nil {
			t.Fatalf("new request: %v", err)
		}
		req.Host = host
		if token {
			req.Header.Set("Authorization", "Bearer "+testAdminToken)
		}
		resp, err := client.Do(req)
		if err != nil {
			t.Fatalf("https request: %v", err)
		}
		body, err := io.ReadAll(resp.Body)
		_ = resp.Body.Close()
		if err != nil {
			t.Fatalf("read body: %v", err)
		}
		return resp, body
	}

	allowed := []string{
		"127.0.0.1:8443",
		"localhost",
		"[::1]:8443",
		"sql-audit.corp.local:8443",
		"SQL-AUDIT.CORP.LOCAL",
		"ctl.example:9443",
	}
	for _, host := range allowed {
		t.Run("allows "+host, func(t *testing.T) {
			resp, body := do(t, host, "/api/session", true)
			if resp.StatusCode != http.StatusOK {
				t.Fatalf("status = %d body = %s", resp.StatusCode, body)
			}
			if got := strings.TrimSpace(string(body)); got != `{"ok":true}` {
				t.Fatalf("body = %s, want session ok", got)
			}
			if got := resp.Header.Get("Strict-Transport-Security"); got != "max-age=31536000" {
				t.Fatalf("Strict-Transport-Security = %q", got)
			}
			if resp.TLS == nil || resp.TLS.Version < tls.VersionTLS12 {
				t.Fatalf("TLS = %+v, want >= TLS 1.2", resp.TLS)
			}
		})
	}

	for _, host := range []string{"evil.example.com", "evil.example.com:8443"} {
		t.Run("rejects "+host, func(t *testing.T) {
			resp, body := do(t, host, "/api/session", true)
			if resp.StatusCode != http.StatusForbidden {
				t.Fatalf("status = %d, want 403; body %s", resp.StatusCode, body)
			}
			if got := resp.Header.Get("Strict-Transport-Security"); got != "max-age=31536000" {
				t.Fatalf("Strict-Transport-Security on 403 = %q", got)
			}
			if ct := resp.Header.Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
				t.Fatalf("content-type = %q", ct)
			}
			var payload map[string]any
			if err := json.Unmarshal(body, &payload); err != nil {
				t.Fatalf("decode error body %s: %v", body, err)
			}
			if msg, ok := payload["error"].(string); !ok || msg != "host not allowed" {
				t.Fatalf("body = %s, want host not allowed", body)
			}
		})
	}

	t.Run("api still requires admin token over https", func(t *testing.T) {
		resp, body := do(t, "sql-audit.corp.local", "/api/events", false)
		if resp.StatusCode != http.StatusUnauthorized {
			t.Fatalf("status = %d, want 401; body %s", resp.StatusCode, body)
		}
		if got := resp.Header.Get("WWW-Authenticate"); got != "Bearer" {
			t.Fatalf("WWW-Authenticate = %q", got)
		}
	})
}

func TestLoadHTTPTLSConfigRejectsBadFiles(t *testing.T) {
	cert1, key1 := writeSelfSignedPair(t)
	cert2, key2 := writeSelfSignedPair(t)
	if _, err := api.LoadHTTPTLSConfig(cert1, key1); err != nil {
		t.Fatalf("valid pair rejected: %v", err)
	}
	t.Run("missing cert", func(t *testing.T) {
		if _, err := api.LoadHTTPTLSConfig(filepath.Join(t.TempDir(), "missing.crt"), key1); err == nil {
			t.Fatal("missing cert accepted")
		}
	})
	t.Run("missing key", func(t *testing.T) {
		if _, err := api.LoadHTTPTLSConfig(cert1, filepath.Join(t.TempDir(), "missing.key")); err == nil {
			t.Fatal("missing key accepted")
		}
	})
	t.Run("cert and key mismatch", func(t *testing.T) {
		_, err := api.LoadHTTPTLSConfig(cert1, key2)
		if err == nil {
			t.Fatal("mismatched cert/key accepted")
		}
		if !strings.Contains(strings.ToLower(err.Error()), "tls") && !strings.Contains(strings.ToLower(err.Error()), "certificate") {
			t.Fatalf("error is not clear: %v", err)
		}
	})
	t.Run("malformed cert", func(t *testing.T) {
		bad := filepath.Join(t.TempDir(), "bad.crt")
		if err := os.WriteFile(bad, []byte("not a pem"), 0o600); err != nil {
			t.Fatalf("write bad cert: %v", err)
		}
		if _, err := api.LoadHTTPTLSConfig(bad, key2); err == nil {
			t.Fatal("malformed cert accepted")
		}
	})
	_ = cert2
}

func TestPlainHTTPHasNoHSTS(t *testing.T) {
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)
	rec := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodGet, "/api/session", nil)
	req.Host = "127.0.0.1:8080"
	req.Header.Set("Authorization", "Bearer "+testAdminToken)
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d", rec.Code)
	}
	if got := rec.Header().Get("Strict-Transport-Security"); got != "" {
		t.Fatalf("plain HTTP response has HSTS %q", got)
	}
}
