package api_test

import (
	"bytes"
	"context"
	"crypto/x509"
	"encoding/json"
	"encoding/pem"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

var archiveMasterKey = bytes.Repeat([]byte{4}, 32)

type archiveJSON struct {
	Enabled     bool   `json:"enabled"`
	Destination string `json:"destination"`
}

func newArchiveEnv(t *testing.T) (http.Handler, *store.Store, string) {
	t.Helper()
	dataDir := t.TempDir()
	h, st := newStorageEnv(t, dataDir, api.WithSMTPSettings(nil, archiveMasterKey))
	return h, st, dataDir
}

func getArchive(t *testing.T, h http.Handler) archiveJSON {
	t.Helper()
	w := storageReq(h, "GET", "/api/settings/archive", "")
	if w.Code != http.StatusOK {
		t.Fatalf("GET archive = %d %s", w.Code, w.Body)
	}
	var got archiveJSON
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	return got
}

func putArchive(h http.Handler, body string) *httptest.ResponseRecorder {
	return storageReq(h, "PUT", "/api/settings/archive", body)
}

func TestArchiveSettingsDefaultAndRoundTrip(t *testing.T) {
	h, _, _ := newArchiveEnv(t)
	if got := getArchive(t, h); got.Enabled || got.Destination != "" {
		t.Fatalf("default = %+v", got)
	}
	dest := t.TempDir()
	body, _ := json.Marshal(archiveJSON{Enabled: true, Destination: dest})
	w := putArchive(h, string(body))
	if w.Code != http.StatusOK {
		t.Fatalf("PUT = %d %s", w.Code, w.Body)
	}
	var echoed archiveJSON
	if err := json.Unmarshal(w.Body.Bytes(), &echoed); err != nil || echoed != (archiveJSON{true, dest}) {
		t.Fatalf("PUT body = %s (%v)", w.Body, err)
	}
	if got := getArchive(t, h); got != (archiveJSON{true, dest}) {
		t.Fatalf("GET = %+v", got)
	}
	if entries, _ := os.ReadDir(dest); len(entries) != 0 {
		t.Fatalf("probe left files behind: %v", entries)
	}
	// Disabling keeps the folder and needs no probe.
	body, _ = json.Marshal(archiveJSON{Enabled: false, Destination: dest})
	if w := putArchive(h, string(body)); w.Code != http.StatusOK {
		t.Fatalf("disable = %d %s", w.Code, w.Body)
	}
	if got := getArchive(t, h); got != (archiveJSON{false, dest}) {
		t.Fatalf("after disable = %+v", got)
	}
	if w := putArchive(h, `{"enabled":false,"destination":""}`); w.Code != http.StatusOK {
		t.Fatalf("clear = %d %s", w.Code, w.Body)
	}
}

func TestArchiveSettingsRejectionsLeaveStoredValue(t *testing.T) {
	h, _, _ := newArchiveEnv(t)
	good := t.TempDir()
	body, _ := json.Marshal(archiveJSON{Enabled: true, Destination: good})
	if w := putArchive(h, string(body)); w.Code != http.StatusOK {
		t.Fatal(w.Body)
	}
	file := filepath.Join(t.TempDir(), "f.txt")
	if err := os.WriteFile(file, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	missing, _ := json.Marshal(filepath.Join(t.TempDir(), "does-not-exist"))
	isFile, _ := json.Marshal(file)
	cases := []struct{ name, body, want string }{
		{"missing folder", `{"enabled":true,"destination":` + string(missing) + `}`, "does not exist"},
		{"not a folder", `{"enabled":true,"destination":` + string(isFile) + `}`, "not a folder"},
		{"relative", `{"enabled":true,"destination":"relative/dir"}`, "absolute path"},
		{"enabled without destination", `{"enabled":true,"destination":""}`, "destination"},
		{"disabled relative", `{"enabled":false,"destination":"relative"}`, "absolute path"},
		{"missing enabled", `{"destination":"` + "x" + `"}`, "enabled"},
		{"unknown field", `{"enabled":false,"destination":"","bogus":1}`, ""},
		{"invalid json", `{`, ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			w := putArchive(h, tc.body)
			if w.Code != http.StatusBadRequest {
				t.Fatalf("status = %d %s, want 400", w.Code, w.Body)
			}
			var e map[string]string
			if err := json.Unmarshal(w.Body.Bytes(), &e); err != nil || e["error"] == "" || !strings.Contains(e["error"], tc.want) {
				t.Fatalf("error body = %s, want it to contain %q", w.Body, tc.want)
			}
			if got := getArchive(t, h); got != (archiveJSON{true, good}) {
				t.Fatalf("stored value changed to %+v", got)
			}
		})
	}
}

func TestArchiveSettingsUnwritableDestinationNamesTheCause(t *testing.T) {
	if os.Getuid() == 0 {
		t.Skip("root can write anywhere")
	}
	h, _, _ := newArchiveEnv(t)
	dir := t.TempDir()
	if err := os.Chmod(dir, 0o500); err != nil {
		t.Skip("cannot make a read-only folder here")
	}
	t.Cleanup(func() { _ = os.Chmod(dir, 0o700) })
	if f, err := os.Create(filepath.Join(dir, "probe")); err == nil {
		_ = f.Close()
		t.Skip("folder is still writable on this platform")
	}
	body, _ := json.Marshal(archiveJSON{Enabled: true, Destination: dir})
	w := putArchive(h, string(body))
	if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), "cannot write") {
		t.Fatalf("PUT = %d %s, want 400 mentioning cannot write", w.Code, w.Body)
	}
}

func TestArchiveSettingsEnableNeedsSigningKey(t *testing.T) {
	h, _ := newStorageEnv(t, "") // no data directory, no master key
	body, _ := json.Marshal(archiveJSON{Enabled: true, Destination: t.TempDir()})
	w := putArchive(h, string(body))
	if w.Code != http.StatusServiceUnavailable || !strings.Contains(w.Body.String(), "signing key") {
		t.Fatalf("PUT = %d %s, want 503 about the signing key", w.Code, w.Body)
	}
	if got := getArchive(t, h); got.Enabled {
		t.Fatalf("archiving enabled without a signing key: %+v", got)
	}
}

func TestArchiveSettingsMethods(t *testing.T) {
	h, _, _ := newArchiveEnv(t)
	for _, tc := range []struct{ method, path, allow string }{
		{"POST", "/api/settings/archive", "GET, PUT"},
		{"DELETE", "/api/settings/archive", "GET, PUT"},
		{"POST", "/api/settings/archive/public-key", "GET"},
		{"PUT", "/api/settings/archive/public-key", "GET"},
	} {
		w := storageReq(h, tc.method, tc.path, "")
		if w.Code != http.StatusMethodNotAllowed || w.Header().Get("Allow") != tc.allow {
			t.Errorf("%s %s = %d allow %q", tc.method, tc.path, w.Code, w.Header().Get("Allow"))
		}
	}
}

func TestArchivePublicKeyPEMGeneratedOnce(t *testing.T) {
	h, _, dataDir := newArchiveEnv(t)
	w := storageReq(h, "GET", "/api/settings/archive/public-key", "")
	if w.Code != http.StatusOK {
		t.Fatalf("GET public key = %d %s", w.Code, w.Body)
	}
	if ct := w.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/x-pem-file") {
		t.Fatalf("content type = %q", ct)
	}
	block, _ := pem.Decode(w.Body.Bytes())
	if block == nil || block.Type != "PUBLIC KEY" {
		t.Fatalf("body is not a PUBLIC KEY PEM: %q", w.Body)
	}
	if _, err := x509.ParsePKIXPublicKey(block.Bytes); err != nil {
		t.Fatal(err)
	}
	again := storageReq(h, "GET", "/api/settings/archive/public-key", "")
	if again.Body.String() != w.Body.String() {
		t.Fatal("public key changed between calls")
	}
	key, err := archive.EnsureKey(dataDir, archiveMasterKey)
	if err != nil || string(key.PublicPEM()) != w.Body.String() {
		t.Fatalf("served key differs from the data directory key: %v", err)
	}
	raw, err := os.ReadFile(filepath.Join(dataDir, archive.KeyFileName))
	if err != nil || bytes.Contains(w.Body.Bytes(), raw) {
		t.Fatalf("key file: %v", err)
	}
}

func TestArchivePublicKeyUnavailableWithoutMasterKey(t *testing.T) {
	h, _ := newStorageEnv(t, t.TempDir())
	if w := storageReq(h, "GET", "/api/settings/archive/public-key", ""); w.Code != http.StatusServiceUnavailable {
		t.Fatalf("GET = %d %s, want 503", w.Code, w.Body)
	}
}

func TestArchiveSettingsReportUnreadableSigningKey(t *testing.T) {
	h, st, dataDir := newArchiveEnv(t)
	if got := storageReq(h, "GET", "/api/settings/archive", ""); strings.Contains(got.Body.String(), "key_error") {
		t.Fatalf("healthy key reported an error: %s", got.Body)
	}
	if err := os.WriteFile(filepath.Join(dataDir, archive.KeyFileName), []byte("corrupt"), 0o600); err != nil {
		t.Fatal(err)
	}
	const curated = "archive signing key is unavailable (restore the original archive-signing.key.enc and master key)"
	w := storageReq(h, "GET", "/api/settings/archive", "")
	var got struct {
		KeyError string `json:"key_error"`
	}
	if w.Code != http.StatusOK || json.Unmarshal(w.Body.Bytes(), &got) != nil || got.KeyError != curated {
		t.Fatalf("GET = %d %s, want curated key_error %q", w.Code, w.Body, curated)
	}
	body, _ := json.Marshal(archiveJSON{Enabled: true, Destination: t.TempDir()})
	w = putArchive(h, string(body))
	if w.Code != http.StatusServiceUnavailable || strings.TrimSpace(w.Body.String()) != `{"error":"`+curated+`"}` {
		t.Fatalf("PUT = %d %s, want 503 with the curated message", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), "wrong master key") || strings.Contains(w.Body.String(), "corrupted") {
		t.Fatalf("PUT leaked the raw key error: %s", w.Body)
	}
	if b, _ := os.ReadFile(filepath.Join(dataDir, archive.KeyFileName)); string(b) != "corrupt" {
		t.Fatal("unreadable key file was overwritten")
	}
	// The archive day verification endpoint uses the same key helper and must
	// carry the curated message, never the raw cause.
	if err := st.PutArchivedUnit(context.Background(), store.ArchivedSegment{
		ArchivedDay: store.ArchivedDay{Day: "2026-03-02"}, Seq: 1,
	}); err != nil {
		t.Fatal(err)
	}
	w = storageReq(h, "POST", "/api/archive/days/2026-03-02/verify", "")
	if w.Code != http.StatusServiceUnavailable || strings.TrimSpace(w.Body.String()) != `{"error":"`+curated+`"}` {
		t.Fatalf("verify = %d %s, want 503 with the curated message", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), "wrong master key") || strings.Contains(w.Body.String(), "corrupted") {
		t.Fatalf("verify leaked the raw key error: %s", w.Body)
	}
	// Disabling still works with an unreadable key.
	if w := putArchive(h, `{"enabled":false,"destination":""}`); w.Code != http.StatusOK {
		t.Fatalf("disable = %d %s", w.Code, w.Body)
	}
}
