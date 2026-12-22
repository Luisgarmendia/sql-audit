package api_test

import (
	"bytes"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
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
