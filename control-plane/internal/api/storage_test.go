package api_test

import (
	"archive/zip"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/backup"
	"github.com/sqlaudit/control-plane/internal/config"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/version"
)

func newStorageEnv(t *testing.T, dataDir string, opts ...api.Option) (http.Handler, *store.Store) {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "controld.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	all := append([]api.Option{}, opts...)
	if dataDir != "" {
		all = append(all, api.WithDataDir(dataDir))
	}
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken, all...)
	return withToken(h), st
}

func storageReq(h http.Handler, method, target, body string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "127.0.0.1:8080"
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

type storageJSON struct {
	Events        int64   `json:"events"`
	DBBytes       int64   `json:"db_bytes"`
	WALBytes      int64   `json:"wal_bytes"`
	OldestEventAt *string `json:"oldest_event_at"`
	NewestEventAt *string `json:"newest_event_at"`
	RetentionDays int     `json:"retention_days"`

	SearchIndexState   string `json:"search_index_state"`
	SearchIndexPercent int    `json:"search_index_percent"`
}

func decodeStorage(t *testing.T, w *httptest.ResponseRecorder) storageJSON {
	t.Helper()
	var v storageJSON
	if err := json.Unmarshal(w.Body.Bytes(), &v); err != nil {
		t.Fatalf("decode storage %q: %v", w.Body, err)
	}
	return v
}

func TestStorageRoutesRequireAuthAndHost(t *testing.T) {
	st := mustStore(t)
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken, api.WithDataDir(t.TempDir()))
	routes := [][3]string{
		{"GET", "/api/storage", ""},
		{"PATCH", "/api/storage", `{"retention_days":5}`},
		{"POST", "/api/backup", `{"passphrase":"correct horse battery"}`},
	}
	for _, rt := range routes {
		for _, authz := range []string{"", "Bearer wrong-token"} {
			if w := doAuth(h, rt[0], rt[1], rt[2], authz); w.Code != http.StatusUnauthorized {
				t.Errorf("%s %s authz=%q = %d, want 401", rt[0], rt[1], authz, w.Code)
			}
		}
	}
	for _, rt := range routes {
		r := httptest.NewRequest(rt[0], rt[1], strings.NewReader(rt[2]))
		r.Host = "evil.example.com"
		r.Header.Set("Authorization", "Bearer "+testAdminToken)
		if rt[2] != "" {
			r.Header.Set("Content-Type", "application/json")
		}
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != http.StatusForbidden {
			t.Errorf("%s %s bad host = %d, want 403", rt[0], rt[1], w.Code)
		}
	}
}

func TestStorageGet(t *testing.T) {
	h, st := newStorageEnv(t, "")
	ctx := context.Background()
	w := storageReq(h, "GET", "/api/storage", "")
	if w.Code != http.StatusOK {
		t.Fatalf("empty storage = %d %s", w.Code, w.Body)
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(w.Body.Bytes(), &raw); err != nil {
		t.Fatal(err)
	}
	if len(raw) != 9 {
		t.Fatalf("storage keys = %d %v, want 9", len(raw), raw)
	}
	empty := decodeStorage(t, w)
	if empty.SearchIndexState != store.SearchIndexReady || empty.SearchIndexPercent != 100 {
		t.Fatalf("fresh search index = %q %d%%, want ready 100%%", empty.SearchIndexState, empty.SearchIndexPercent)
	}
	if empty.Events != 0 || empty.OldestEventAt != nil || empty.NewestEventAt != nil || empty.RetentionDays != store.DefaultRetentionDays {
		t.Fatalf("empty storage = %+v", empty)
	}
	if _, _, _, _, _, err := st.StorageStats(ctx); err != nil {
		t.Fatal(err)
	}

	seedStore(t, st)
	w = storageReq(h, "GET", "/api/storage", "")
	if w.Code != http.StatusOK {
		t.Fatalf("storage = %d %s", w.Code, w.Body)
	}
	got := decodeStorage(t, w)
	events, dbBytes, walBytes, oldest, newest, err := st.StorageStats(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if got.Events != 4 || events != 4 {
		t.Fatalf("events = %d (store %d), want 4", got.Events, events)
	}
	if got.DBBytes != dbBytes || got.WALBytes != walBytes {
		t.Fatalf("bytes = %d/%d, store %d/%d", got.DBBytes, got.WALBytes, dbBytes, walBytes)
	}
	if oldest == nil || newest == nil {
		t.Fatalf("store times = %v / %v", oldest, newest)
	}
	if got.OldestEventAt == nil || *got.OldestEventAt != "2026-02-01T09:00:01Z" {
		t.Fatalf("oldest = %v, want 2026-02-01T09:00:01Z", got.OldestEventAt)
	}
	if got.NewestEventAt == nil || *got.NewestEventAt != "2026-02-01T09:00:04Z" {
		t.Fatalf("newest = %v, want 2026-02-01T09:00:04Z", got.NewestEventAt)
	}
	if got.RetentionDays != 90 {
		t.Fatalf("retention_days = %d, want 90", got.RetentionDays)
	}
}

func TestStoragePatchRetentionDays(t *testing.T) {
	h, _ := newStorageEnv(t, "")
	checkGet := func(want int) {
		t.Helper()
		w := storageReq(h, "GET", "/api/storage", "")
		if w.Code != http.StatusOK {
			t.Fatalf("GET storage = %d %s", w.Code, w.Body)
		}
		if got := decodeStorage(t, w).RetentionDays; got != want {
			t.Fatalf("retention_days = %d, want %d", got, want)
		}
	}
	checkGet(90)
	for _, days := range []int{30, 0, 365, 1, 3650} {
		w := storageReq(h, "PATCH", "/api/storage", `{"retention_days":`+itoa(days)+`}`)
		if w.Code != http.StatusOK {
			t.Fatalf("PATCH %d = %d %s", days, w.Code, w.Body)
		}
		var resp struct {
			RetentionDays int `json:"retention_days"`
		}
		if err := json.Unmarshal(w.Body.Bytes(), &resp); err != nil || resp.RetentionDays != days {
			t.Fatalf("PATCH response = %s, err %v", w.Body, err)
		}
		if len(strings.Split(strings.TrimSpace(w.Body.String()), ",")) != 1 {
			t.Fatalf("PATCH response has unexpected fields: %s", w.Body)
		}
		checkGet(days)
	}
	// Leave a known value for the rejected-request checks.
	if w := storageReq(h, "PATCH", "/api/storage", `{"retention_days":44}`); w.Code != http.StatusOK {
		t.Fatal(w.Body)
	}
	rejections := []struct {
		name, body string
		mention    bool
	}{
		{"negative", `{"retention_days":-1}`, true},
		{"above max", `{"retention_days":3651}`, true},
		{"overflow", `{"retention_days":99999999999999999999}`, true},
		{"non-integer string", `{"retention_days":"30"}`, true},
		{"non-integer float", `{"retention_days":1.5}`, true},
		{"non-integer bool", `{"retention_days":true}`, true},
		{"null", `{"retention_days":null}`, true},
		{"missing", `{}`, true},
		{"unknown field", `{"retention_days":5,"bogus":1}`, false},
		{"invalid json", `{`, false},
	}
	for _, tc := range rejections {
		t.Run(tc.name, func(t *testing.T) {
			w := storageReq(h, "PATCH", "/api/storage", tc.body)
			if w.Code != http.StatusBadRequest {
				t.Fatalf("status = %d %s, want 400", w.Code, w.Body)
			}
			var body map[string]string
			if err := json.Unmarshal(w.Body.Bytes(), &body); err != nil || body["error"] == "" {
				t.Fatalf("error body = %s (%v)", w.Body, err)
			}
			if tc.mention && !strings.Contains(body["error"], "retention_days") {
				t.Fatalf("error = %q, want mention of retention_days", body["error"])
			}
			checkGet(44)
		})
	}
	r := httptest.NewRequest("PATCH", "/api/storage", strings.NewReader(`{"retention_days":5}`))
	r.Host = "127.0.0.1:8080"
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	r.Header.Set("Content-Type", "text/plain")
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusUnsupportedMediaType {
		t.Fatalf("wrong content type = %d", w.Code)
	}
	if w := storageReq(h, "POST", "/api/storage", ""); w.Code != http.StatusMethodNotAllowed || w.Header().Get("Allow") != "GET, PATCH" {
		t.Fatalf("POST storage = %d Allow=%q", w.Code, w.Header().Get("Allow"))
	}
	checkGet(44)
}

func itoa(n int) string {
	b, _ := json.Marshal(n)
	return string(b)
}

type manifestFileJSON struct {
	Size   int64  `json:"size"`
	SHA256 string `json:"sha256"`
}

type manifestJSON struct {
	Version   string                      `json:"version"`
	CreatedAt string                      `json:"created_at"`
	Files     map[string]manifestFileJSON `json:"files"`
}

func writeBackupFixtureDir(t *testing.T, withMaster bool) string {
	t.Helper()
	dir := t.TempDir()
	files := map[string]string{
		"ca.crt":        "CA-CERT-PEM",
		"ca.key.enc":    "ENCRYPTED-CA-KEY",
		"unrelated.txt": "must not be backed up",
	}
	if withMaster {
		files["master.key"] = "MASTER-KEY-BASE64"
	}
	for name, content := range files {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	return dir
}

// The backup carries the raw key (restorable on another machine) however it
// is stored on disk, and never the machine-bound protected file.
func TestBackupContainsRawKeyNotProtectedFile(t *testing.T) {
	dataDir := writeBackupFixtureDir(t, false)
	key, err := config.MasterKey(dataDir, func(string) string { return "" }, slog.New(slog.DiscardHandler))
	if err != nil {
		t.Fatal(err)
	}
	h, st := newStorageEnv(t, dataDir)
	seedStore(t, st)
	w := storageReq(h, "POST", "/api/backup", backupBody)
	if w.Code != http.StatusOK {
		t.Fatalf("backup = %d %s", w.Code, w.Body)
	}
	zipData, err := backup.Decrypt(w.Body.Bytes(), backupPass)
	if err != nil {
		t.Fatal(err)
	}
	zr, err := zip.NewReader(bytes.NewReader(zipData), int64(len(zipData)))
	if err != nil {
		t.Fatal(err)
	}
	var got []byte
	for _, f := range zr.File {
		if f.Name == "master.key.dpapi" {
			t.Fatal("machine-bound protected key file included in backup")
		}
		if f.Name == "master.key" {
			rc, err := f.Open()
			if err != nil {
				t.Fatal(err)
			}
			got, _ = io.ReadAll(rc)
			_ = rc.Close()
		}
	}
	if want := base64.StdEncoding.EncodeToString(key) + "\n"; string(got) != want {
		t.Fatal("backup key entry is not the raw key")
	}
}

func TestBackupEndpointZipAndManifest(t *testing.T) {
	prev := version.Version
	version.Version = "1.2.3"
	t.Cleanup(func() { version.Version = prev })

	for _, withMaster := range []bool{true, false} {
		name := "with master key"
		if !withMaster {
			name = "without master key"
		}
		t.Run(name, func(t *testing.T) {
			dataDir := writeBackupFixtureDir(t, withMaster)
			h, st := newStorageEnv(t, dataDir)
			seedStore(t, st)

			w := storageReq(h, "POST", "/api/backup", backupBody)
			if w.Code != http.StatusOK {
				t.Fatalf("backup = %d %s", w.Code, w.Body)
			}
			if ct := w.Header().Get("Content-Type"); ct != "application/octet-stream" {
				t.Fatalf("Content-Type = %q", ct)
			}
			if cc := w.Header().Get("Cache-Control"); cc != "no-store" {
				t.Fatalf("Cache-Control = %q", cc)
			}
			cd := w.Header().Get("Content-Disposition")
			if !regexp.MustCompile(`^attachment; filename="sqlaudit-backup-\d{8}-\d{6}\.sqlbackup"$`).MatchString(cd) {
				t.Fatalf("Content-Disposition = %q", cd)
			}

			zipData, err := backup.Decrypt(w.Body.Bytes(), backupPass)
			if err != nil {
				t.Fatalf("decrypt: %v", err)
			}
			zr, err := zip.NewReader(bytes.NewReader(zipData), int64(len(zipData)))
			if err != nil {
				t.Fatalf("open zip: %v", err)
			}
			entries := map[string][]byte{}
			for _, f := range zr.File {
				if f.FileInfo().IsDir() {
					t.Fatalf("unexpected directory entry %q", f.Name)
				}
				rc, err := f.Open()
				if err != nil {
					t.Fatal(err)
				}
				data, err := io.ReadAll(rc)
				_ = rc.Close()
				if err != nil {
					t.Fatal(err)
				}
				entries[f.Name] = data
			}
			wantNames := []string{"ca.crt", "ca.key.enc", "controld.db", "manifest.json"}
			if withMaster {
				wantNames = append(wantNames, "master.key")
			}
			sort.Strings(wantNames)
			var gotNames []string
			for n := range entries {
				gotNames = append(gotNames, n)
			}
			sort.Strings(gotNames)
			if strings.Join(gotNames, ",") != strings.Join(wantNames, ",") {
				t.Fatalf("zip entries = %v, want %v", gotNames, wantNames)
			}

			var m manifestJSON
			if err := json.Unmarshal(entries["manifest.json"], &m); err != nil {
				t.Fatalf("manifest json: %v (%s)", err, entries["manifest.json"])
			}
			if m.Version != "1.2.3" {
				t.Fatalf("manifest version = %q", m.Version)
			}
			if _, err := time.Parse(time.RFC3339, m.CreatedAt); err != nil {
				t.Fatalf("manifest created_at = %q: %v", m.CreatedAt, err)
			}
			if _, ok := m.Files["manifest.json"]; ok {
				t.Fatal("manifest lists itself")
			}
			if len(m.Files) != len(wantNames)-1 {
				t.Fatalf("manifest files = %v, want %d entries", m.Files, len(wantNames)-1)
			}
			for _, n := range wantNames {
				if n == "manifest.json" {
					continue
				}
				mf, ok := m.Files[n]
				if !ok {
					t.Fatalf("manifest missing %q", n)
				}
				sum := sha256.Sum256(entries[n])
				if mf.Size != int64(len(entries[n])) || mf.SHA256 != hex.EncodeToString(sum[:]) {
					t.Fatalf("manifest entry %q = %+v, data len %d", n, mf, len(entries[n]))
				}
			}
			if !withMaster {
				if _, ok := entries["master.key"]; ok {
					t.Fatal("master.key included when absent")
				}
			}
			if string(entries["ca.crt"]) != "CA-CERT-PEM" || string(entries["ca.key.enc"]) != "ENCRYPTED-CA-KEY" {
				t.Fatalf("CA entries corrupted")
			}
			if withMaster && string(entries["master.key"]) != "MASTER-KEY-BASE64" {
				t.Fatalf("master key entry corrupted")
			}

			snapPath := filepath.Join(t.TempDir(), "snapshot.db")
			if err := os.WriteFile(snapPath, entries["controld.db"], 0o600); err != nil {
				t.Fatal(err)
			}
			snap, err := store.Open(snapPath)
			if err != nil {
				t.Fatalf("open backup db: %v", err)
			}
			defer snap.Close()
			_, total, err := snap.QueryEvents(context.Background(), store.EventFilter{Limit: store.MaxEventLimit})
			if err != nil {
				t.Fatal(err)
			}
			if total != 4 {
				t.Fatalf("backup db events = %d, want 4", total)
			}
		})
	}
}

func TestBackupEndpointErrorIsJSONAndNoPartialFile(t *testing.T) {
	h, _ := newStorageEnv(t, t.TempDir())
	w := storageReq(h, "POST", "/api/backup", backupBody)
	if w.Code != http.StatusInternalServerError {
		t.Fatalf("backup with missing CA files = %d %s, want 500", w.Code, w.Body)
	}
	if ct := w.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
		t.Fatalf("Content-Type = %q, want JSON", ct)
	}
	if cd := w.Header().Get("Content-Disposition"); cd != "" {
		t.Fatalf("failed backup set Content-Disposition = %q", cd)
	}
	var body map[string]string
	if err := json.Unmarshal(w.Body.Bytes(), &body); err != nil || body["error"] == "" {
		t.Fatalf("error body = %s (%v)", w.Body, err)
	}
}

const backupPass = "correct horse battery"

var backupBody = `{"passphrase":"` + backupPass + `"}`

func TestBackupEndpointStreamsV2AndCleansTempFiles(t *testing.T) {
	dataDir := writeBackupFixtureDir(t, true)
	h, st := newStorageEnv(t, dataDir)
	seedStore(t, st)

	w := storageReq(h, "POST", "/api/backup", backupBody)
	if w.Code != http.StatusOK {
		t.Fatalf("backup = %d %s", w.Code, w.Body)
	}
	if cl := w.Header().Get("Content-Length"); cl != strconv.Itoa(w.Body.Len()) {
		t.Fatalf("Content-Length = %q, body len %d", cl, w.Body.Len())
	}
	body := w.Body.Bytes()
	if !backup.IsEncrypted(body) {
		t.Fatal("response is not an encrypted backup")
	}
	dir := t.TempDir()
	encPath := filepath.Join(dir, "response.sqlbackup")
	if err := os.WriteFile(encPath, body, 0o600); err != nil {
		t.Fatal(err)
	}
	zipPath := filepath.Join(dir, "response.zip")
	if err := backup.DecryptFile(encPath, zipPath, backupPass); err != nil {
		t.Fatalf("DecryptFile response: %v", err)
	}
	zr, err := zip.OpenReader(zipPath)
	if err != nil {
		t.Fatalf("open decrypted response zip: %v", err)
	}
	defer zr.Close()
	names := map[string]bool{}
	for _, f := range zr.File {
		names[f.Name] = true
	}
	for _, name := range []string{"controld.db", "ca.crt", "ca.key.enc", "manifest.json"} {
		if !names[name] {
			t.Fatalf("response zip missing %q (entries %v)", name, names)
		}
	}
	if got := stagingDirs(t, dataDir); len(got) != 0 {
		t.Fatalf("staging dirs after backup = %v, want none", got)
	}
	entries, err := os.ReadDir(dataDir)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range entries {
		name := e.Name()
		if strings.HasPrefix(name, "backup-staging-") || strings.HasSuffix(name, ".sqlbackup") || strings.HasSuffix(name, ".tmp") {
			t.Fatalf("leftover temporary backup file %q in data dir", name)
		}
	}
}

func TestBackupEndpointValidationAndMethods(t *testing.T) {
	dataDir := writeBackupFixtureDir(t, true)
	h, st := newStorageEnv(t, dataDir)
	seedStore(t, st)

	for _, tc := range []struct {
		name, body string
		code       int
		msg        string
	}{
		{"short passphrase", `{"passphrase":"short"}`, 400, "passphrase must be at least 12 characters"},
		{"missing passphrase", `{}`, 400, "passphrase must be at least 12 characters"},
		{"too long", `{"passphrase":"` + strings.Repeat("a", 1025) + `"}`, 400, "passphrase must be at most 1024 characters"},
		{"unknown field", `{"passphrase":"` + backupPass + `","extra":1}`, 400, "invalid JSON body"},
		{"not json", `nope`, 400, "invalid JSON body"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := storageReq(h, "POST", "/api/backup", tc.body)
			if w.Code != tc.code {
				t.Fatalf("code = %d %s", w.Code, w.Body)
			}
			var body map[string]string
			if err := json.Unmarshal(w.Body.Bytes(), &body); err != nil || body["error"] != tc.msg {
				t.Fatalf("body = %s (%v), want error %q", w.Body, err, tc.msg)
			}
			if w.Header().Get("Content-Disposition") != "" {
				t.Fatal("error response set Content-Disposition")
			}
		})
	}
	for _, m := range []string{"GET", "PUT", "DELETE"} {
		if w := storageReq(h, m, "/api/backup", ""); w.Code != http.StatusMethodNotAllowed {
			t.Fatalf("%s backup = %d, want 405", m, w.Code)
		}
	}
}

func TestBackupEndpointWrongPassphraseAndNoLeak(t *testing.T) {
	dataDir := writeBackupFixtureDir(t, true)
	var logs bytes.Buffer
	st, err := store.Open(filepath.Join(t.TempDir(), "controld.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	h := withToken(api.NewHandler(st, slog.New(slog.NewTextHandler(&logs, nil)), testAdminToken, api.WithDataDir(dataDir)))

	w := storageReq(h, "POST", "/api/backup", backupBody)
	if w.Code != http.StatusOK {
		t.Fatalf("backup = %d %s", w.Code, w.Body)
	}
	if _, err := backup.Decrypt(w.Body.Bytes(), "not the right passphrase"); err == nil {
		t.Fatal("wrong passphrase decrypted the backup")
	}
	if bytes.Contains(w.Body.Bytes(), []byte("MASTER-KEY-BASE64")) {
		t.Fatal("response contains plaintext master key")
	}
	// Failure path (missing CA files) must not log the passphrase either.
	h2 := withToken(api.NewHandler(st, slog.New(slog.NewTextHandler(&logs, nil)), testAdminToken, api.WithDataDir(t.TempDir())))
	if w := storageReq(h2, "POST", "/api/backup", backupBody); w.Code != http.StatusInternalServerError {
		t.Fatalf("backup = %d", w.Code)
	} else if strings.Contains(w.Body.String(), backupPass) {
		t.Fatal("error body leaks passphrase")
	}
	if strings.Contains(logs.String(), backupPass) {
		t.Fatalf("logs leak passphrase: %s", logs.String())
	}
}

func TestMain(m *testing.M) {
	// Cheap argon2 so backup tests do not derive a 64 MiB key every call.
	restore := backup.UseCheapKDFForTests()
	code := m.Run()
	restore()
	os.Exit(code)
}

func stagingDirs(t *testing.T, dataDir string) []string {
	t.Helper()
	entries, err := os.ReadDir(dataDir)
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, e := range entries {
		if strings.HasPrefix(e.Name(), "backup-staging-") {
			out = append(out, e.Name())
		}
	}
	return out
}

func TestBackupRejectsTrailingJSON(t *testing.T) {
	h, _ := newStorageEnv(t, writeBackupFixtureDir(t, true))
	w := storageReq(h, "POST", "/api/backup", backupBody+` {"passphrase":"another passphrase"}`)
	if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), "invalid JSON body") {
		t.Fatalf("trailing data = %d %s, want 400 invalid JSON body", w.Code, w.Body)
	}
}

func TestBackupStagingCleanup(t *testing.T) {
	dataDir := writeBackupFixtureDir(t, true)
	h, _ := newStorageEnv(t, dataDir)

	stale := filepath.Join(dataDir, "backup-staging-stale")
	fresh := filepath.Join(dataDir, "backup-staging-fresh")
	for _, d := range []string{stale, fresh} {
		if err := os.Mkdir(d, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	old := time.Now().Add(-2 * time.Hour)
	if err := os.Chtimes(stale, old, old); err != nil {
		t.Fatal(err)
	}
	if w := storageReq(h, "POST", "/api/backup", backupBody); w.Code != http.StatusOK {
		t.Fatalf("backup = %d %s", w.Code, w.Body)
	}
	if got := stagingDirs(t, dataDir); len(got) != 1 || got[0] != "backup-staging-fresh" {
		t.Fatalf("staging dirs after backup = %v, want only the fresh one", got)
	}

	// Failure path (missing CA files) also leaves no staging dir behind.
	emptyDir := t.TempDir()
	h2, _ := newStorageEnv(t, emptyDir)
	if w := storageReq(h2, "POST", "/api/backup", backupBody); w.Code != http.StatusInternalServerError {
		t.Fatalf("backup = %d", w.Code)
	}
	if got := stagingDirs(t, emptyDir); len(got) != 0 {
		t.Fatalf("staging dirs after failed backup = %v", got)
	}
}

type hugeStatsStore struct {
	*store.Store
	dbBytes  int64
	walBytes int64
}

func (h *hugeStatsStore) StorageStats(ctx context.Context) (events int64, dbBytes, walBytes int64, oldest, newest *time.Time, err error) {
	events, _, _, oldest, newest, err = h.Store.StorageStats(ctx)
	return events, h.dbBytes, h.walBytes, oldest, newest, err
}

func TestBuildBackupArchiveHasNoInMemoryCap(t *testing.T) {
	dataDir := writeBackupFixtureDir(t, true)
	st, err := store.Open(filepath.Join(t.TempDir(), "controld.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	huge := &hugeStatsStore{Store: st, dbBytes: 8 << 30, walBytes: 2 << 30}
	archive, err := api.BuildBackupArchive(context.Background(), huge, dataDir,
		slog.New(slog.NewTextHandler(io.Discard, nil)))
	if err != nil {
		t.Fatalf("BuildBackupArchive above old cap: %v", err)
	}
	t.Cleanup(func() { _ = archive.Remove() })
	if archive.Path == "" {
		t.Fatal("archive path is empty")
	}
	info, err := os.Stat(archive.Path)
	if err != nil {
		t.Fatalf("stat archive: %v", err)
	}
	if info.Size() <= 0 {
		t.Fatalf("archive size = %d, want > 0", info.Size())
	}
	zr, err := zip.OpenReader(archive.Path)
	if err != nil {
		t.Fatalf("open archive zip: %v", err)
	}
	names := map[string]bool{}
	for _, f := range zr.File {
		names[f.Name] = true
	}
	if err := zr.Close(); err != nil {
		t.Fatalf("close archive zip: %v", err)
	}
	for _, name := range []string{"controld.db", "ca.crt", "ca.key.enc", "master.key", "manifest.json"} {
		if !names[name] {
			t.Fatalf("archive zip missing %q (entries %v)", name, names)
		}
	}
	if err := archive.Remove(); err != nil {
		t.Fatalf("remove archive: %v", err)
	}
	if _, err := os.Stat(filepath.Dir(archive.Path)); !os.IsNotExist(err) {
		t.Fatalf("staging dir still exists after Remove: %v", err)
	}
	if got := stagingDirs(t, dataDir); len(got) != 0 {
		t.Fatalf("staging dirs after Remove = %v, want none", got)
	}
}

func TestEventsStatementQParam(t *testing.T) {
	h, st := newStorageEnv(t, "")
	ctx := context.Background()
	at := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	for i, stmt := range []string{"DROP TABLE dbo.orders", "select 1"} {
		s := stmt
		e := store.Event{
			ID: "st" + itoa(i), OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver",
			Category: "ddl", Action: "EXEC", Principal: "sa", Success: true, Severity: "info",
			SessionID: "s", SequenceNo: uint64(i + 1), Raw: "{}", Statement: &s,
		}
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	w := storageReq(h, "GET", "/api/events?statement_q=drop+table", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status %d %s", w.Code, w.Body)
	}
	var got struct {
		Total int `json:"total"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil || got.Total != 1 {
		t.Fatalf("statement_q total = %d, %v (%s)", got.Total, err, w.Body)
	}
}

func TestStoragePatchRetentionErrorsAreClear(t *testing.T) {
	h, _ := newStorageEnv(t, "")
	for body, want := range map[string]string{
		`{"retention_days":3651}`: "between 0 and 3650",
		`{"retention_days":-1}`:   "between 0 and 3650",
		`{"retention_days":1.5}`:  "must be an integer",
	} {
		w := storageReq(h, "PATCH", "/api/storage", body)
		if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), want) {
			t.Fatalf("%s = %d %s, want 400 containing %q", body, w.Code, w.Body, want)
		}
	}
}

func TestBackupIncludesArchiveSigningKeyWhenPresent(t *testing.T) {
	dataDir := writeBackupFixtureDir(t, false)
	h, _ := newStorageEnv(t, dataDir)
	entryNames := func() map[string][]byte {
		w := storageReq(h, "POST", "/api/backup", backupBody)
		if w.Code != http.StatusOK {
			t.Fatalf("backup = %d %s", w.Code, w.Body)
		}
		zipData, err := backup.Decrypt(w.Body.Bytes(), backupPass)
		if err != nil {
			t.Fatal(err)
		}
		zr, err := zip.NewReader(bytes.NewReader(zipData), int64(len(zipData)))
		if err != nil {
			t.Fatal(err)
		}
		out := map[string][]byte{}
		for _, f := range zr.File {
			rc, _ := f.Open()
			out[f.Name], _ = io.ReadAll(rc)
			_ = rc.Close()
		}
		return out
	}
	if _, ok := entryNames()["archive-signing.key.enc"]; ok {
		t.Fatal("backup lists a signing key that does not exist")
	}
	if err := os.WriteFile(filepath.Join(dataDir, "archive-signing.key.enc"), []byte("SEALED-SIGNING-KEY"), 0o600); err != nil {
		t.Fatal(err)
	}
	entries := entryNames()
	if string(entries["archive-signing.key.enc"]) != "SEALED-SIGNING-KEY" {
		t.Fatalf("backup entries = %v, want the sealed signing key", len(entries))
	}
	var m manifestJSON
	if err := json.Unmarshal(entries["manifest.json"], &m); err != nil {
		t.Fatal(err)
	}
	sum := sha256.Sum256([]byte("SEALED-SIGNING-KEY"))
	if m.Files["archive-signing.key.enc"].SHA256 != hex.EncodeToString(sum[:]) {
		t.Fatalf("manifest = %+v, want the signing key listed with its hash", m.Files)
	}
}

func TestStorageReportsPendingLateArchiveRows(t *testing.T) {
	h, st := newStorageEnv(t, "")
	pending := func() int {
		t.Helper()
		w := storageReq(h, "GET", "/api/storage", "")
		var got struct {
			Late *int `json:"archive_late_rows"`
		}
		if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil || got.Late == nil {
			t.Fatalf("GET storage = %s (%v), want archive_late_rows", w.Body, err)
		}
		return *got.Late
	}
	if n := pending(); n != 0 {
		t.Fatalf("pending = %d, want 0", n)
	}
	ctx := context.Background()
	if err := st.PutArchivedDay(ctx, store.ArchivedDay{Day: "2026-02-01", Status: store.ArchiveStatusArchived}); err != nil {
		t.Fatal(err)
	}
	at := time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC)
	if _, _, _, err := st.InsertBatch(ctx, []store.Event{{
		ID: "late", OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver", Category: "dml",
		Action: "SELECT", Principal: "p", Success: true, Severity: "info", SessionID: "s", SequenceNo: 1, Raw: "{}",
	}}); err != nil {
		t.Fatal(err)
	}
	if n := pending(); n != 1 {
		t.Fatalf("pending = %d, want 1", n)
	}
}
