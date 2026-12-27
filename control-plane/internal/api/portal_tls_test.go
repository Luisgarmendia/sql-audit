package api_test

import (
	"bytes"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/hex"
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
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

type portalTLSCertOut struct {
	Subject           string   `json:"subject"`
	Issuer            string   `json:"issuer"`
	DNSNames          []string `json:"dns_names"`
	NotBefore         string   `json:"not_before"`
	NotAfter          string   `json:"not_after"`
	FingerprintSHA256 string   `json:"fingerprint_sha256"`
	DaysRemaining     int      `json:"days_remaining"`
}

type portalTLSStatusOut struct {
	Managed     bool              `json:"managed"`
	Reason      string            `json:"reason"`
	HostMatches *bool             `json:"host_matches"`
	Certificate *portalTLSCertOut `json:"certificate"`
}

type portalTLSUpdateOut struct {
	OK          bool              `json:"ok"`
	HostMatches bool              `json:"host_matches"`
	Certificate *portalTLSCertOut `json:"certificate"`
}

func makePortalCert(t *testing.T, cn string, dns []string, ips []net.IP, notBefore, notAfter time.Time, serial int64) ([]byte, []byte) {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	tmpl := &x509.Certificate{
		SerialNumber:          big.NewInt(serial),
		Subject:               pkix.Name{CommonName: cn},
		NotBefore:             notBefore.UTC(),
		NotAfter:              notAfter.UTC(),
		KeyUsage:              x509.KeyUsageDigitalSignature | x509.KeyUsageKeyEncipherment,
		ExtKeyUsage:           []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
		BasicConstraintsValid: true,
		DNSNames:              dns,
		IPAddresses:           ips,
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
	if err != nil {
		t.Fatalf("create certificate: %v", err)
	}
	keyDER, err := x509.MarshalECPrivateKey(key)
	if err != nil {
		t.Fatalf("marshal key: %v", err)
	}
	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
	keyPEM := pem.EncodeToMemory(&pem.Block{Type: "EC PRIVATE KEY", Bytes: keyDER})
	return certPEM, keyPEM
}

func portalCertFingerprint(t *testing.T, certPEM []byte) string {
	t.Helper()
	block, _ := pem.Decode(certPEM)
	if block == nil {
		t.Fatal("certificate PEM has no block")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		t.Fatalf("parse certificate: %v", err)
	}
	return portalDERFingerprint(cert.Raw)
}

func portalDERFingerprint(der []byte) string {
	sum := sha256.Sum256(der)
	return hex.EncodeToString(sum[:])
}

func portalKeyMarker(keyPEM []byte) string {
	for _, line := range strings.Split(string(keyPEM), "\n") {
		line = strings.TrimSpace(line)
		if line != "" && !strings.HasPrefix(line, "-----") {
			return line
		}
	}
	return ""
}

func writePortalPair(t *testing.T, certFile, keyFile string, certPEM, keyPEM []byte, modTime time.Time) {
	t.Helper()
	if err := os.WriteFile(certFile, certPEM, 0o600); err != nil {
		t.Fatalf("write cert: %v", err)
	}
	if err := os.WriteFile(keyFile, keyPEM, 0o600); err != nil {
		t.Fatalf("write key: %v", err)
	}
	if !modTime.IsZero() {
		if err := os.Chtimes(certFile, modTime, modTime); err != nil {
			t.Fatalf("chtimes cert: %v", err)
		}
		if err := os.Chtimes(keyFile, modTime, modTime); err != nil {
			t.Fatalf("chtimes key: %v", err)
		}
	}
}

func portalTLSBody(t *testing.T, certPEM, keyPEM []byte) string {
	t.Helper()
	b, err := json.Marshal(map[string]string{"cert_pem": string(certPEM), "key_pem": string(keyPEM)})
	if err != nil {
		t.Fatalf("marshal body: %v", err)
	}
	return string(b)
}

type portalTLSEnv struct {
	h        http.Handler
	st       *store.Store
	logs     *bytes.Buffer
	clock    time.Time
	portal   *api.PortalTLS
	certFile string
	keyFile  string
	dir      string
}

func newPortalTLSEnv(t *testing.T, clock time.Time, certPEM, keyPEM []byte) *portalTLSEnv {
	t.Helper()
	dir := t.TempDir()
	certFile := filepath.Join(dir, "portal.crt")
	keyFile := filepath.Join(dir, "portal.key")
	if certPEM == nil || keyPEM == nil {
		certPEM, keyPEM = makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
			nil, clock.Add(-24*time.Hour), clock.Add(30*24*time.Hour+time.Hour), 1)
	}
	writePortalPair(t, certFile, keyFile, certPEM, keyPEM, time.Time{})
	logs := &bytes.Buffer{}
	log := slog.New(slog.NewTextHandler(logs, nil))
	p, err := api.NewPortalTLS(certFile, keyFile, log)
	if err != nil {
		t.Fatalf("NewPortalTLS: %v", err)
	}
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	h := api.NewHandler(st, log, testAdminToken,
		api.WithPortalTLS(p),
		api.WithClock(func() time.Time { return clock }),
		api.WithAllowedHTTPHosts("portal.example.com", "other.example.com"),
	)
	return &portalTLSEnv{h: h, st: st, logs: logs, clock: clock, portal: p, certFile: certFile, keyFile: keyFile, dir: dir}
}

func (e *portalTLSEnv) do(method, target, body, host, ctype string) *httptest.ResponseRecorder {
	if host == "" {
		host = "127.0.0.1:8080"
	}
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = host
	if body != "" {
		if ctype == "" {
			ctype = "application/json"
		}
		r.Header.Set("Content-Type", ctype)
	}
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	w := httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	return w
}

func TestPortalTLSGetNotManaged(t *testing.T) {
	h := withToken(api.NewHandler(mustStore(t), slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken))
	w := alarmReq(h, "GET", "/api/settings/tls", "")
	if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"managed":false,"reason":"controld does not terminate TLS"}` {
		t.Fatalf("GET tls = %d %s, want 200 not managed", w.Code, w.Body)
	}
}

func TestPortalTLSGetMetadataAndHostMatch(t *testing.T) {
	clock := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	notBefore := clock.Add(-24 * time.Hour)
	notAfter := clock.Add(30*24*time.Hour + time.Hour)
	certPEM, keyPEM := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
		nil, notBefore, notAfter, 1)
	e := newPortalTLSEnv(t, clock, certPEM, keyPEM)
	wantFP := portalCertFingerprint(t, certPEM)

	cases := []struct {
		name    string
		host    string
		matches bool
	}{
		{"loopback", "127.0.0.1:8080", true},
		{"hostname match", "portal.example.com:8443", true},
		{"hostname mismatch", "other.example.com", false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			w := e.do(http.MethodGet, "/api/settings/tls", "", tc.host, "")
			if w.Code != http.StatusOK {
				t.Fatalf("status = %d body = %s", w.Code, w.Body)
			}
			var out portalTLSStatusOut
			if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
				t.Fatalf("decode %s: %v", w.Body, err)
			}
			if !out.Managed || out.Reason != "" || out.HostMatches == nil || *out.HostMatches != tc.matches || out.Certificate == nil {
				t.Fatalf("response = %+v, want managed host_matches=%v", out, tc.matches)
			}
			c := out.Certificate
			if c.Subject != "CN=portal.example.com" || c.Issuer != "CN=portal.example.com" {
				t.Fatalf("subject/issuer = %q / %q", c.Subject, c.Issuer)
			}
			if len(c.DNSNames) != 1 || c.DNSNames[0] != "portal.example.com" {
				t.Fatalf("dns_names = %v", c.DNSNames)
			}
			if c.NotBefore != notBefore.Format(time.RFC3339) || c.NotAfter != notAfter.Format(time.RFC3339) {
				t.Fatalf("validity = %s .. %s", c.NotBefore, c.NotAfter)
			}
			if c.FingerprintSHA256 != wantFP {
				t.Fatalf("fingerprint = %s, want %s", c.FingerprintSHA256, wantFP)
			}
			if c.DaysRemaining != 30 {
				t.Fatalf("days_remaining = %d, want 30", c.DaysRemaining)
			}
			if strings.Contains(w.Body.String(), "PRIVATE KEY") || strings.Contains(w.Body.String(), portalKeyMarker(keyPEM)) {
				t.Fatalf("GET leaked key material: %s", w.Body)
			}
		})
	}

	t.Run("exact contract keys", func(t *testing.T) {
		w := e.do(http.MethodGet, "/api/settings/tls", "", "127.0.0.1:8080", "")
		var top map[string]json.RawMessage
		if err := json.Unmarshal(w.Body.Bytes(), &top); err != nil {
			t.Fatal(err)
		}
		for _, k := range []string{"managed", "host_matches", "certificate"} {
			if _, ok := top[k]; !ok {
				t.Fatalf("top-level missing %q: %s", k, w.Body)
			}
		}
		if len(top) != 3 {
			t.Fatalf("top-level keys = %v, want 3", top)
		}
		var cert map[string]json.RawMessage
		if err := json.Unmarshal(top["certificate"], &cert); err != nil {
			t.Fatal(err)
		}
		wantKeys := []string{"subject", "issuer", "dns_names", "not_before", "not_after", "fingerprint_sha256", "days_remaining"}
		if len(cert) != len(wantKeys) {
			t.Fatalf("certificate keys = %v, want %v", cert, wantKeys)
		}
		for _, k := range wantKeys {
			if _, ok := cert[k]; !ok {
				t.Fatalf("certificate missing %q: %s", k, top["certificate"])
			}
		}
	})
}

func TestPortalTLSPutNotManaged(t *testing.T) {
	h := withToken(api.NewHandler(mustStore(t), slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken))
	w := alarmReq(h, "PUT", "/api/settings/tls", `{"cert_pem":"x","key_pem":"y"}`)
	if w.Code != http.StatusConflict || strings.TrimSpace(w.Body.String()) != `{"error":"portal tls is not managed by controld"}` {
		t.Fatalf("PUT tls unmanaged = %d %s, want 409", w.Code, w.Body)
	}
}

func TestPortalTLSPutValidationAndFilesUnchanged(t *testing.T) {
	clock := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	initialCert, initialKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
		nil, clock.Add(-24*time.Hour), clock.Add(30*24*time.Hour+time.Hour), 1)
	e := newPortalTLSEnv(t, clock, initialCert, initialKey)
	initialFP := portalCertFingerprint(t, initialCert)
	oldCert, err := os.ReadFile(e.certFile)
	if err != nil {
		t.Fatal(err)
	}
	oldKey, err := os.ReadFile(e.keyFile)
	if err != nil {
		t.Fatal(err)
	}

	validCert, validKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
		nil, clock.Add(-time.Hour), clock.Add(60*24*time.Hour+2*time.Hour), 2)
	_, otherKey := makePortalCert(t, "other.example.com", []string{"other.example.com"},
		nil, clock.Add(-time.Hour), clock.Add(60*24*time.Hour), 3)
	expiredCert, expiredKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
		nil, clock.Add(-48*time.Hour), clock.Add(-time.Hour), 4)
	futureCert, futureKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
		nil, clock.Add(24*time.Hour), clock.Add(72*time.Hour), 5)
	tooBigBody, _ := json.Marshal(map[string]string{"cert_pem": strings.Repeat("a", 256<<10), "key_pem": ""})

	cases := []struct {
		name       string
		body       string
		ctype      string
		host       string
		wantStatus int
		wantError  string
	}{
		{"wrong content type", portalTLSBody(t, validCert, validKey), "text/plain", "127.0.0.1:8080", http.StatusUnsupportedMediaType, "content type must be application/json"},
		{"invalid json", "{", "application/json", "127.0.0.1:8080", http.StatusBadRequest, "invalid JSON body"},
		{"unknown field", `{"cert_pem":"x","key_pem":"y","extra":1}`, "application/json", "127.0.0.1:8080", http.StatusBadRequest, "invalid JSON body"},
		{"too large", string(tooBigBody), "application/json", "127.0.0.1:8080", http.StatusRequestEntityTooLarge, "request body too large"},
		{"empty cert", portalTLSBody(t, nil, validKey), "application/json", "127.0.0.1:8080", http.StatusBadRequest, "invalid certificate"},
		{"invalid cert", portalTLSBody(t, []byte("not a pem"), validKey), "application/json", "127.0.0.1:8080", http.StatusBadRequest, "invalid certificate"},
		{"empty key", portalTLSBody(t, validCert, nil), "application/json", "127.0.0.1:8080", http.StatusBadRequest, "invalid private key"},
		{"invalid key", portalTLSBody(t, validCert, []byte("not a key")), "application/json", "127.0.0.1:8080", http.StatusBadRequest, "invalid private key"},
		{"key mismatch", portalTLSBody(t, validCert, otherKey), "application/json", "127.0.0.1:8080", http.StatusBadRequest, "certificate and key do not match"},
		{"expired", portalTLSBody(t, expiredCert, expiredKey), "application/json", "127.0.0.1:8080", http.StatusBadRequest, "certificate is expired"},
		{"not yet valid", portalTLSBody(t, futureCert, futureKey), "application/json", "127.0.0.1:8080", http.StatusBadRequest, "certificate is not yet valid"},
		{"host mismatch", portalTLSBody(t, validCert, validKey), "application/json", "other.example.com", http.StatusBadRequest, "certificate does not match host other.example.com"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			w := e.do(http.MethodPut, "/api/settings/tls", tc.body, tc.host, tc.ctype)
			if w.Code != tc.wantStatus {
				t.Fatalf("status = %d, want %d; body %s", w.Code, tc.wantStatus, w.Body)
			}
			var body map[string]any
			if err := json.Unmarshal(w.Body.Bytes(), &body); err != nil {
				t.Fatalf("decode %s: %v", w.Body, err)
			}
			if len(body) != 1 || body["error"] != tc.wantError {
				t.Fatalf("body = %s, want error %q", w.Body, tc.wantError)
			}
			gotCert, err := os.ReadFile(e.certFile)
			if err != nil {
				t.Fatal(err)
			}
			gotKey, err := os.ReadFile(e.keyFile)
			if err != nil {
				t.Fatal(err)
			}
			if !bytes.Equal(gotCert, oldCert) || !bytes.Equal(gotKey, oldKey) {
				t.Fatal("rejected PUT changed certificate or key files")
			}
			meta := e.do(http.MethodGet, "/api/settings/tls", "", "127.0.0.1:8080", "")
			var out portalTLSStatusOut
			if err := json.Unmarshal(meta.Body.Bytes(), &out); err != nil {
				t.Fatal(err)
			}
			if out.Certificate == nil || out.Certificate.FingerprintSHA256 != initialFP {
				t.Fatalf("live certificate changed after rejected PUT: %s", meta.Body)
			}
			if strings.Contains(w.Body.String(), "PRIVATE KEY") || strings.Contains(w.Body.String(), portalKeyMarker(validKey)) {
				t.Fatalf("error response leaked key material: %s", w.Body)
			}
		})
	}
	for _, marker := range []string{"PRIVATE KEY", portalKeyMarker(validKey), portalKeyMarker(otherKey), portalKeyMarker(expiredKey), portalKeyMarker(futureKey), portalKeyMarker(initialKey)} {
		if marker != "" && strings.Contains(e.logs.String(), marker) {
			t.Fatalf("logs leaked key material %q: %s", marker, e.logs)
		}
	}
}

func TestPortalTLSPutSuccessUpdatesFilesLiveAndAudits(t *testing.T) {
	clock := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	initialCert, initialKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
		nil, clock.Add(-24*time.Hour), clock.Add(30*24*time.Hour+time.Hour), 1)
	e := newPortalTLSEnv(t, clock, initialCert, initialKey)
	newCert, newKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com", "alt.example.com"},
		nil, clock.Add(-time.Hour), clock.Add(60*24*time.Hour+2*time.Hour), 2)
	newFP := portalCertFingerprint(t, newCert)

	w := e.do(http.MethodPut, "/api/settings/tls", portalTLSBody(t, newCert, newKey), "portal.example.com", "application/json")
	if w.Code != http.StatusOK {
		t.Fatalf("PUT = %d %s, want 200", w.Code, w.Body)
	}
	var out portalTLSUpdateOut
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
		t.Fatalf("decode %s: %v", w.Body, err)
	}
	if !out.OK || !out.HostMatches || out.Certificate == nil {
		t.Fatalf("PUT response = %+v", out)
	}
	if out.Certificate.FingerprintSHA256 != newFP || out.Certificate.DaysRemaining != 60 {
		t.Fatalf("certificate metadata = %+v", out.Certificate)
	}
	if len(out.Certificate.DNSNames) != 2 {
		t.Fatalf("dns_names = %v", out.Certificate.DNSNames)
	}
	for _, marker := range []string{"PRIVATE KEY", portalKeyMarker(newKey)} {
		if strings.Contains(w.Body.String(), marker) {
			t.Fatalf("PUT response leaked key material %s", w.Body)
		}
	}
	gotCert, err := os.ReadFile(e.certFile)
	if err != nil {
		t.Fatal(err)
	}
	gotKey, err := os.ReadFile(e.keyFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(gotCert, newCert) || !bytes.Equal(gotKey, newKey) {
		t.Fatal("PUT did not write the new certificate or key files")
	}
	entries, err := os.ReadDir(e.dir)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 2 {
		t.Fatalf("leftover temporary files in %s: %v", e.dir, entries)
	}
	if runtime.GOOS != "windows" {
		info, err := os.Stat(e.keyFile)
		if err != nil {
			t.Fatal(err)
		}
		if info.Mode().Perm() != 0o600 {
			t.Fatalf("key mode = %o, want 600", info.Mode().Perm())
		}
	}
	// The live holder swapped immediately, without waiting for a reload check.
	cert, err := e.portal.TLSConfig().GetCertificate(&tls.ClientHelloInfo{})
	if err != nil || cert == nil {
		t.Fatalf("GetCertificate after PUT = %v, %v", cert, err)
	}
	if len(cert.Certificate) == 0 || portalDERFingerprint(cert.Certificate[0]) != newFP {
		t.Fatal("live TLS holder did not adopt the new certificate")
	}
	// GET reports the new metadata immediately.
	meta := e.do(http.MethodGet, "/api/settings/tls", "", "127.0.0.1:8080", "")
	var status portalTLSStatusOut
	if err := json.Unmarshal(meta.Body.Bytes(), &status); err != nil {
		t.Fatal(err)
	}
	if status.Certificate == nil || status.Certificate.FingerprintSHA256 != newFP {
		t.Fatalf("GET after PUT = %s", meta.Body)
	}
	// Existing admin audit captures the PUT without secrets.
	audit := e.do(http.MethodGet, "/api/auth/audit", "", "127.0.0.1:8080", "")
	if audit.Code != http.StatusOK {
		t.Fatalf("audit GET = %d %s", audit.Code, audit.Body)
	}
	var auditOut struct {
		Entries []struct {
			Actor  string `json:"actor"`
			Method string `json:"method"`
			Path   string `json:"path"`
			Status int    `json:"status"`
		} `json:"entries"`
	}
	if err := json.Unmarshal(audit.Body.Bytes(), &auditOut); err != nil {
		t.Fatal(err)
	}
	found := false
	for _, entry := range auditOut.Entries {
		if entry.Method == http.MethodPut && entry.Path == "/api/settings/tls" && entry.Status == http.StatusOK && entry.Actor == "token de administrador" {
			found = true
		}
	}
	if !found {
		t.Fatalf("admin audit missing PUT /api/settings/tls: %s", audit.Body)
	}
	if strings.Contains(audit.Body.String(), "PRIVATE KEY") || strings.Contains(audit.Body.String(), portalKeyMarker(newKey)) {
		t.Fatalf("audit leaked key material: %s", audit.Body)
	}

	if runtime.GOOS != "windows" {
		t.Run("preserves existing key permissions", func(t *testing.T) {
			if err := os.Chmod(e.keyFile, 0o640); err != nil {
				t.Fatal(err)
			}
			thirdCert, thirdKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
				nil, clock.Add(-time.Hour), clock.Add(90*24*time.Hour), 3)
			w := e.do(http.MethodPut, "/api/settings/tls", portalTLSBody(t, thirdCert, thirdKey), "127.0.0.1:8080", "application/json")
			if w.Code != http.StatusOK {
				t.Fatalf("PUT = %d %s", w.Code, w.Body)
			}
			info, err := os.Stat(e.keyFile)
			if err != nil {
				t.Fatal(err)
			}
			if info.Mode().Perm() != 0o640 {
				t.Fatalf("key mode = %o, want preserved 640", info.Mode().Perm())
			}
		})
	}
	for _, key := range [][]byte{initialKey, newKey} {
		if marker := portalKeyMarker(key); marker != "" && strings.Contains(e.logs.String(), marker) {
			t.Fatalf("logs leaked key material %q: %s", marker, e.logs)
		}
	}
	if strings.Contains(e.logs.String(), "PRIVATE KEY") {
		t.Fatalf("logs mention private key PEM: %s", e.logs)
	}
}

func TestPortalTLSLoopbackSkipsHostnameCheck(t *testing.T) {
	clock := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	initialCert, initialKey := makePortalCert(t, "portal.example.com", []string{"portal.example.com"},
		nil, clock.Add(-24*time.Hour), clock.Add(30*24*time.Hour), 1)
	e := newPortalTLSEnv(t, clock, initialCert, initialKey)
	otherHostCert, otherHostKey := makePortalCert(t, "otherhost.example.com", []string{"otherhost.example.com"},
		nil, clock.Add(-time.Hour), clock.Add(30*24*time.Hour+time.Hour), 2)
	w := e.do(http.MethodPut, "/api/settings/tls", portalTLSBody(t, otherHostCert, otherHostKey), "127.0.0.1:8080", "application/json")
	if w.Code != http.StatusOK {
		t.Fatalf("loopback PUT with mismatching SAN = %d %s, want 200", w.Code, w.Body)
	}
	var out portalTLSUpdateOut
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
		t.Fatal(err)
	}
	if !out.OK || !out.HostMatches || out.Certificate == nil || out.Certificate.FingerprintSHA256 != portalCertFingerprint(t, otherHostCert) {
		t.Fatalf("response = %+v", out)
	}
}

func TestPortalTLSHotReloadValidAndInvalidReplacement(t *testing.T) {
	dir := t.TempDir()
	certFile := filepath.Join(dir, "portal.crt")
	keyFile := filepath.Join(dir, "portal.key")
	now := time.Now().UTC()
	cert1, key1 := makePortalCert(t, "one.example.test", []string{"one.example.test"}, nil, now.Add(-time.Hour), now.Add(30*24*time.Hour), 1)
	cert2, key2 := makePortalCert(t, "two-longer.example.test", []string{"two-longer.example.test"}, nil, now.Add(-time.Hour), now.Add(31*24*time.Hour), 2)
	cert3, key3 := makePortalCert(t, "three-even-longer.example.test", []string{"three-even-longer.example.test"}, nil, now.Add(-time.Hour), now.Add(32*24*time.Hour), 3)
	writePortalPair(t, certFile, keyFile, cert1, key1, now)
	logs := &bytes.Buffer{}
	log := slog.New(slog.NewTextHandler(logs, nil))
	p, err := api.NewPortalTLS(certFile, keyFile, log)
	if err != nil {
		t.Fatalf("NewPortalTLS: %v", err)
	}
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	tlsLis := tls.NewListener(lis, p.TLSConfig())
	srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusNoContent) })}
	go func() { _ = srv.Serve(tlsLis) }()
	t.Cleanup(func() {
		_ = srv.Close()
		_ = lis.Close()
	})

	peerFP := func() string {
		t.Helper()
		conn, err := tls.Dial("tcp", lis.Addr().String(), &tls.Config{InsecureSkipVerify: true})
		if err != nil {
			t.Fatalf("tls dial: %v", err)
		}
		defer conn.Close()
		return portalDERFingerprint(conn.ConnectionState().PeerCertificates[0].Raw)
	}
	fp1 := portalCertFingerprint(t, cert1)
	fp2 := portalCertFingerprint(t, cert2)
	fp3 := portalCertFingerprint(t, cert3)
	if got := peerFP(); got != fp1 {
		t.Fatalf("initial peer fingerprint = %s, want %s", got, fp1)
	}

	writePortalPair(t, certFile, keyFile, cert2, key2, now.Add(time.Second))
	if err := p.Refresh(); err != nil {
		t.Fatalf("Refresh valid pair: %v", err)
	}
	if got := peerFP(); got != fp2 {
		t.Fatalf("reloaded peer fingerprint = %s, want %s", got, fp2)
	}

	// Partial replacement: cert updated but key still the previous one.
	if err := os.WriteFile(certFile, cert3, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(certFile, now.Add(2*time.Second), now.Add(2*time.Second)); err != nil {
		t.Fatal(err)
	}
	if err := p.Refresh(); err == nil {
		t.Fatal("Refresh accepted a mismatched partial replacement")
	}
	if got := peerFP(); got != fp2 {
		t.Fatalf("invalid replacement changed served cert to %s, want %s", got, fp2)
	}
	if !strings.Contains(logs.String(), "portal tls certificate reload failed") {
		t.Fatalf("invalid replacement did not log a clear error: %s", logs)
	}

	writePortalPair(t, certFile, keyFile, cert3, key3, now.Add(3*time.Second))
	if err := p.Refresh(); err != nil {
		t.Fatalf("Refresh after repair: %v", err)
	}
	if got := peerFP(); got != fp3 {
		t.Fatalf("repaired peer fingerprint = %s, want %s", got, fp3)
	}
	for _, key := range [][]byte{key1, key2, key3} {
		if marker := portalKeyMarker(key); marker != "" && strings.Contains(logs.String(), marker) {
			t.Fatalf("hot reload logs leaked key material %q: %s", marker, logs)
		}
	}
	if strings.Contains(logs.String(), "PRIVATE KEY") {
		t.Fatalf("hot reload logs mention private key PEM: %s", logs)
	}
}

func TestNewPortalTLSRejectsBadStartupFiles(t *testing.T) {
	cert1, key1 := makePortalCert(t, "one.example.test", []string{"one.example.test"}, nil, time.Now().Add(-time.Hour), time.Now().Add(time.Hour), 1)
	_, key2 := makePortalCert(t, "two.example.test", []string{"two.example.test"}, nil, time.Now().Add(-time.Hour), time.Now().Add(time.Hour), 2)
	dir := t.TempDir()
	certFile := filepath.Join(dir, "ok.crt")
	keyFile := filepath.Join(dir, "ok.key")
	writePortalPair(t, certFile, keyFile, cert1, key1, time.Time{})
	mismatchKeyFile := filepath.Join(dir, "other.key")
	if err := os.WriteFile(mismatchKeyFile, key2, 0o600); err != nil {
		t.Fatal(err)
	}
	badFile := filepath.Join(dir, "bad.crt")
	if err := os.WriteFile(badFile, []byte("not a pem"), 0o600); err != nil {
		t.Fatal(err)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	if _, err := api.NewPortalTLS(certFile, keyFile, log); err != nil {
		t.Fatalf("valid pair rejected: %v", err)
	}
	cases := []struct {
		name, cert, key string
	}{
		{"missing cert", filepath.Join(dir, "missing.crt"), keyFile},
		{"missing key", certFile, filepath.Join(dir, "missing.key")},
		{"mismatch", certFile, mismatchKeyFile},
		{"malformed cert", badFile, keyFile},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := api.NewPortalTLS(tc.cert, tc.key, log)
			if err == nil {
				t.Fatal("invalid startup pair accepted")
			}
			if marker := portalKeyMarker(key1); marker != "" && strings.Contains(err.Error(), marker) {
				t.Fatalf("startup error leaked key material: %v", err)
			}
		})
	}
}
