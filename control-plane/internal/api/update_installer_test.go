package api_test

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/update"
	"github.com/sqlaudit/control-plane/internal/version"
)

const platformInstallerName = "sqlaudit-platform-setup-0.1.7.exe"

func newUpdateInstallerHandler(t *testing.T, current string, status update.Status, d update.Downloader) http.Handler {
	t.Helper()
	prev := version.Version
	version.Version = current
	t.Cleanup(func() { version.Version = prev })
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return withToken(api.NewHandler(st, log, testAdminToken,
		api.WithUpdateStatus(func() update.Status { return status }),
		api.WithUpdateDownloader(d),
	))
}

func installerStatus(source string) update.Status {
	return update.Status{
		LatestVersion: "0.1.7",
		Installer:     platformInstallerName,
		InstallerURL:  source,
		CheckedAt:     t0,
	}
}

func TestUpdateInstallerStreamsAsset(t *testing.T) {
	want := []byte("MZ\x00\xff exact installer bytes")
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write(want)
	}))
	defer srv.Close()
	h := newUpdateInstallerHandler(t, "0.1.6", installerStatus(srv.URL+"/"+platformInstallerName),
		update.Downloader{Client: srv.Client(), MaxBytes: 1 << 20})
	rec := get(t, h, "/api/update/installer")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	if got := rec.Header().Get("Content-Type"); got != "application/octet-stream" {
		t.Errorf("Content-Type = %q", got)
	}
	if got, wantCD := rec.Header().Get("Content-Disposition"), `attachment; filename="`+platformInstallerName+`"`; got != wantCD {
		t.Errorf("Content-Disposition = %q, want %q", got, wantCD)
	}
	if !bytes.Equal(rec.Body.Bytes(), want) {
		t.Errorf("body = %q, want the exact installer bytes %q", rec.Body.Bytes(), want)
	}
}

func TestUpdateInstallerNotFound(t *testing.T) {
	for name, status := range map[string]update.Status{
		"never checked":              {},
		"check failed":               {LatestVersion: "0.1.7", Err: "verify failed", CheckedAt: t0},
		"up to date":                 {LatestVersion: "0.1.6", CheckedAt: t0},
		"not the platform installer": {LatestVersion: "0.1.7", Installer: "setup.exe", InstallerURL: "https://github.com/x/setup.exe", CheckedAt: t0},
		"no installer url":           {LatestVersion: "0.1.7", Installer: platformInstallerName, CheckedAt: t0},
	} {
		t.Run(name, func(t *testing.T) {
			h := newUpdateInstallerHandler(t, "0.1.6", status, update.Downloader{})
			rec := get(t, h, "/api/update/installer")
			if rec.Code != http.StatusNotFound {
				t.Fatalf("status = %d, want 404; body %s", rec.Code, rec.Body.String())
			}
			var body map[string]string
			if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil || body["error"] != "no update available" {
				t.Fatalf("body = %s (%v), want no update available", rec.Body.String(), err)
			}
		})
	}
}

func TestUpdateInstallerUpstreamFailure(t *testing.T) {
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusInternalServerError)
	}))
	defer srv.Close()
	h := newUpdateInstallerHandler(t, "0.1.6", installerStatus(srv.URL+"/"+platformInstallerName),
		update.Downloader{Client: srv.Client()})
	rec := get(t, h, "/api/update/installer")
	if rec.Code != http.StatusBadGateway {
		t.Fatalf("status = %d, want 502; body %s", rec.Code, rec.Body.String())
	}
	var body map[string]string
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil || body["error"] != "update download failed" {
		t.Fatalf("body = %s (%v), want update download failed", rec.Body.String(), err)
	}
	if strings.Contains(rec.Body.String(), srv.URL) || strings.Contains(rec.Body.String(), "500") {
		t.Fatalf("body leaks upstream details: %s", rec.Body.String())
	}
}

func signedInstallerStatus(t *testing.T, version, installerName string, body []byte) update.Status {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	_ = pub
	sig, err := update.SignArtifact(priv, update.ReleaseKeyID, version, uint64(len(body)), updateSHA256Hex(body))
	if err != nil {
		t.Fatal(err)
	}
	st := installerStatus("https://example.invalid/" + installerName)
	st.LatestVersion = version
	st.Installer = installerName
	st.InstallerSHA256 = sig.SHA256
	st.InstallerSignature = &sig
	return st
}

func updateSHA256Hex(b []byte) string {
	sum := sha256.Sum256(b)
	return hex.EncodeToString(sum[:])
}

func TestUpdateEndpointExposesSignedInstallerDescriptor(t *testing.T) {
	body := []byte("MZ signed installer bytes")
	st := signedInstallerStatus(t, "0.1.7", platformInstallerName, body)
	rec := get(t, newUpdateInstallerHandler(t, "0.1.6", st, update.Downloader{}), "/api/update")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	var got struct {
		Installer *update.ArtifactSignature `json:"installer"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &got); err != nil {
		t.Fatalf("decode %s: %v", rec.Body.String(), err)
	}
	if got.Installer == nil {
		t.Fatalf("response has no installer descriptor: %s", rec.Body.String())
	}
	if got.Installer.Version != "0.1.7" || got.Installer.Size != uint64(len(body)) ||
		got.Installer.SHA256 != updateSHA256Hex(body) ||
		got.Installer.KeyID != update.ReleaseKeyID ||
		got.Installer.Signature != st.InstallerSignature.Signature {
		t.Fatalf("installer = %+v, want signed descriptor", got.Installer)
	}
}

func TestUpdateInstallerHeadersCarrySignedDescriptor(t *testing.T) {
	body := []byte("MZ signed installer bytes")
	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write(body)
	}))
	defer srv.Close()
	st := signedInstallerStatus(t, "0.1.7", platformInstallerName, body)
	st.InstallerURL = srv.URL + "/" + platformInstallerName
	h := newUpdateInstallerHandler(t, "0.1.6", st, update.Downloader{Client: srv.Client(), MaxBytes: 1 << 20})
	rec := get(t, h, "/api/update/installer")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	want := map[string]string{
		"X-Update-Version":   "0.1.7",
		"X-Update-Size":      strconv.Itoa(len(body)),
		"X-Update-Sha256":    updateSHA256Hex(body),
		"X-Update-Key-Id":    update.ReleaseKeyID,
		"X-Update-Signature": st.InstallerSignature.Signature,
	}
	for header, value := range want {
		if got := rec.Header().Get(header); got != value {
			t.Errorf("%s = %q, want %q", header, got, value)
		}
	}
}

func TestUpdateEndpointsExposeManifestExpiryAndNextKey(t *testing.T) {
	body := []byte("MZ signed installer bytes")
	st := signedInstallerStatus(t, "0.1.7", platformInstallerName, body)
	st.Expires = "2030-01-02T03:04:05Z"
	st.NextKey = &update.NextKey{KeyID: "next-release-key", PublicKey: base64.StdEncoding.EncodeToString(make([]byte, 32))}
	if st.InstallerSignature != nil {
		st.InstallerSignature.Expires = st.Expires
		st.InstallerSignature.NextKey = st.NextKey
	}
	h := newUpdateInstallerHandler(t, "0.1.6", st, update.Downloader{})
	rec := get(t, h, "/api/update")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	var got struct {
		Expires   string                    `json:"expires"`
		NextKey   *update.NextKey           `json:"next_key"`
		Installer *update.ArtifactSignature `json:"installer"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &got); err != nil {
		t.Fatalf("decode %s: %v", rec.Body.String(), err)
	}
	if got.Expires != st.Expires || got.NextKey == nil || got.NextKey.KeyID != "next-release-key" {
		t.Fatalf("response expiry/next_key = %q / %+v", got.Expires, got.NextKey)
	}
	if got.Installer == nil || got.Installer.Expires != st.Expires || got.Installer.NextKey == nil || got.Installer.NextKey.KeyID != "next-release-key" {
		t.Fatalf("installer descriptor = %+v, want expiry and next_key", got.Installer)
	}

	srv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write(body)
	}))
	defer srv.Close()
	st.InstallerURL = srv.URL + "/" + platformInstallerName
	h = newUpdateInstallerHandler(t, "0.1.6", st, update.Downloader{Client: srv.Client(), MaxBytes: 1 << 20})
	rec = get(t, h, "/api/update/installer")
	if rec.Code != http.StatusOK {
		t.Fatalf("installer status = %d, body %s", rec.Code, rec.Body.String())
	}
	want := map[string]string{
		"X-Update-Expires":         st.Expires,
		"X-Update-Next-Key-Id":     "next-release-key",
		"X-Update-Next-Public-Key": st.NextKey.PublicKey,
	}
	for header, value := range want {
		if got := rec.Header().Get(header); got != value {
			t.Errorf("%s = %q, want %q", header, got, value)
		}
	}
}
