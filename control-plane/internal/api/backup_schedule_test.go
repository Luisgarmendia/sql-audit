package api_test

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/backup"
	"github.com/sqlaudit/control-plane/internal/store"
)

func backupScheduleReq(h http.Handler, method, target, body, token string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "127.0.0.1:8080"
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

type backupScheduleJSON struct {
	Enabled              bool    `json:"enabled"`
	Cadence              string  `json:"cadence"`
	Weekday              *int    `json:"weekday"`
	TimeOfDay            string  `json:"time_of_day"`
	Destination          string  `json:"destination"`
	RetentionCount       int     `json:"retention_count"`
	PassphraseConfigured bool    `json:"passphrase_configured"`
	Timezone             string  `json:"timezone"`
	LastRunAt            *string `json:"last_run_at"`
	LastStatus           string  `json:"last_status"`
	LastError            string  `json:"last_error"`
	LastFile             string  `json:"last_file"`
}

type backupFileJSON struct {
	Name      string `json:"name"`
	SizeBytes int64  `json:"size_bytes"`
	CreatedAt string `json:"created_at"`
}

type backupsJSON struct {
	Directory string           `json:"directory"`
	Backups   []backupFileJSON `json:"backups"`
}

func decodeBackupSchedule(t *testing.T, w *httptest.ResponseRecorder) backupScheduleJSON {
	t.Helper()
	var v backupScheduleJSON
	if err := json.Unmarshal(w.Body.Bytes(), &v); err != nil {
		t.Fatalf("decode backup schedule %q: %v", w.Body, err)
	}
	return v
}

func getBackupSchedule(t *testing.T, h http.Handler) backupScheduleJSON {
	t.Helper()
	w := backupScheduleReq(h, "GET", "/api/backup-schedule", "", testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("GET /api/backup-schedule = %d %s", w.Code, w.Body)
	}
	return decodeBackupSchedule(t, w)
}

func putBackupScheduleBody(t *testing.T, fields map[string]any) string {
	t.Helper()
	data, err := json.Marshal(fields)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func TestBackupScheduleGetDefaultsAndAuth(t *testing.T) {
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", "")
	h, st := newStorageEnv(t, writeBackupFixtureDir(t, true))

	if w := backupScheduleReq(h, "GET", "/api/backup-schedule", "", "wrong-token"); w.Code != http.StatusUnauthorized {
		t.Fatalf("bad token GET = %d %s, want 401", w.Code, w.Body)
	}
	w := backupScheduleReq(h, "GET", "/api/backup-schedule", "", testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("GET = %d %s", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), "passphrase\"") {
		t.Fatalf("GET exposes a passphrase field: %s", w.Body)
	}
	got := decodeBackupSchedule(t, w)
	if got.Enabled || got.Cadence != "daily" || got.Weekday != nil || got.TimeOfDay != "00:00" ||
		got.Destination != "" || got.RetentionCount != 7 || got.PassphraseConfigured ||
		got.Timezone == "" || got.LastRunAt != nil || got.LastStatus != "" || got.LastError != "" || got.LastFile != "" {
		t.Fatalf("defaults = %+v", got)
	}

	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", backupPass)
	w = backupScheduleReq(h, "GET", "/api/backup-schedule", "", testAdminToken)
	if w.Code != http.StatusOK || !decodeBackupSchedule(t, w).PassphraseConfigured {
		t.Fatalf("configured GET = %d %s", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), backupPass) {
		t.Fatal("GET leaked the passphrase")
	}
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", "   ")
	if decodeBackupSchedule(t, backupScheduleReq(h, "GET", "/api/backup-schedule", "", testAdminToken)).PassphraseConfigured {
		t.Fatal("blank passphrase reported configured")
	}
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", backupPass)

	viewer := viewerToken(t, st)
	for _, tc := range []struct{ method, target, body string }{
		{"GET", "/api/backup-schedule", ""},
		{"PUT", "/api/backup-schedule", `{}`},
		{"GET", "/api/backups", ""},
		{"POST", "/api/backups/run", ""},
	} {
		w := backupScheduleReq(h, tc.method, tc.target, tc.body, viewer)
		if w.Code != http.StatusForbidden || strings.TrimSpace(w.Body.String()) != `{"error":"forbidden"}` {
			t.Errorf("viewer %s %s = %d %s, want 403 forbidden", tc.method, tc.target, w.Code, w.Body)
		}
	}

	for _, tc := range []struct{ method, target, allow string }{
		{"POST", "/api/backup-schedule", "GET, PUT"},
		{"POST", "/api/backups", "GET"},
		{"GET", "/api/backups/run", "POST"},
	} {
		w := backupScheduleReq(h, tc.method, tc.target, "", testAdminToken)
		if w.Code != http.StatusMethodNotAllowed || w.Header().Get("Allow") != tc.allow {
			t.Errorf("%s %s = %d Allow=%q, want 405 Allow=%q", tc.method, tc.target, w.Code, w.Header().Get("Allow"), tc.allow)
		}
	}
}

func TestBackupSchedulePutValidationAndPersistence(t *testing.T) {
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", backupPass)
	dataDir := writeBackupFixtureDir(t, true)
	h, st := newStorageEnv(t, dataDir)
	if err := st.SaveTimeZone(context.Background(), "UTC"); err != nil {
		t.Fatal(err)
	}
	dest := t.TempDir()

	body := putBackupScheduleBody(t, map[string]any{
		"enabled": true, "cadence": "weekly", "weekday": 1,
		"time_of_day": "02:30", "destination": dest, "retention_count": 3,
	})
	w := backupScheduleReq(h, "PUT", "/api/backup-schedule", body, testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("PUT weekly = %d %s", w.Code, w.Body)
	}
	got := decodeBackupSchedule(t, w)
	if !got.Enabled || got.Cadence != "weekly" || got.Weekday == nil || *got.Weekday != 1 ||
		got.TimeOfDay != "02:30" || got.Destination != dest || got.RetentionCount != 3 ||
		!got.PassphraseConfigured || got.Timezone != "UTC" || got.LastRunAt != nil ||
		got.LastStatus != "" || got.LastError != "" || got.LastFile != "" {
		t.Fatalf("PUT response = %+v", got)
	}
	if stored, err := st.LoadBackupSchedule(context.Background()); err != nil || !stored.Enabled ||
		stored.Cadence != "weekly" || stored.Weekday == nil || *stored.Weekday != 1 ||
		stored.Destination != dest || stored.RetentionCount != 3 {
		t.Fatalf("stored schedule = %+v, err %v", stored, err)
	}

	// Daily normalizes weekday to null and omitted retention keeps the stored value.
	body = putBackupScheduleBody(t, map[string]any{
		"enabled": false, "cadence": "daily", "weekday": nil,
		"time_of_day": "03:00", "destination": dest,
	})
	w = backupScheduleReq(h, "PUT", "/api/backup-schedule", body, testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("PUT daily = %d %s", w.Code, w.Body)
	}
	got = decodeBackupSchedule(t, w)
	if got.Enabled || got.Cadence != "daily" || got.Weekday != nil || got.RetentionCount != 3 || got.TimeOfDay != "03:00" {
		t.Fatalf("PUT daily response = %+v", got)
	}
	// Omitted weekday on daily is also accepted as null.
	body = putBackupScheduleBody(t, map[string]any{
		"enabled": false, "cadence": "daily",
		"time_of_day": "03:00", "destination": dest, "retention_count": 5,
	})
	if w := backupScheduleReq(h, "PUT", "/api/backup-schedule", body, testAdminToken); w.Code != http.StatusOK ||
		decodeBackupSchedule(t, w).Weekday != nil {
		t.Fatalf("PUT daily omitted weekday = %d %s", w.Code, w.Body)
	}

	existingFile := filepath.Join(t.TempDir(), "file")
	if err := os.WriteFile(existingFile, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	missingDir := filepath.Join(t.TempDir(), "missing")
	valid := func(over map[string]any) map[string]any {
		m := map[string]any{
			"enabled": false, "cadence": "daily", "weekday": nil,
			"time_of_day": "03:00", "destination": dest, "retention_count": 5,
		}
		for k, v := range over {
			if v == nil {
				delete(m, k)
				continue
			}
			if s, ok := v.(string); ok && s == "__omit__" {
				delete(m, k)
				continue
			}
			m[k] = v
		}
		return m
	}
	rejections := []struct {
		name string
		body string
	}{
		{"invalid json", `{`},
		{"unknown field", putBackupScheduleBody(t, valid(map[string]any{"extra": 1}))},
		{"missing cadence", putBackupScheduleBody(t, valid(map[string]any{"cadence": "__omit__"}))},
		{"bad cadence", putBackupScheduleBody(t, valid(map[string]any{"cadence": "hourly"}))},
		{"weekly missing weekday", putBackupScheduleBody(t, valid(map[string]any{"cadence": "weekly", "weekday": "__omit__"}))},
		{"weekly null weekday", putBackupScheduleBody(t, valid(map[string]any{"cadence": "weekly", "weekday": nil}))},
		{"weekly weekday high", putBackupScheduleBody(t, valid(map[string]any{"cadence": "weekly", "weekday": 7}))},
		{"weekly weekday negative", putBackupScheduleBody(t, valid(map[string]any{"cadence": "weekly", "weekday": -1}))},
		{"daily weekday set", putBackupScheduleBody(t, valid(map[string]any{"weekday": 2}))},
		{"bad time short", putBackupScheduleBody(t, valid(map[string]any{"time_of_day": "3:00"}))},
		{"bad time hour", putBackupScheduleBody(t, valid(map[string]any{"time_of_day": "24:00"}))},
		{"bad time minute", putBackupScheduleBody(t, valid(map[string]any{"time_of_day": "03:60"}))},
		{"missing destination", putBackupScheduleBody(t, valid(map[string]any{"destination": "__omit__"}))},
		{"blank destination", putBackupScheduleBody(t, valid(map[string]any{"destination": "  "}))},
		{"relative destination", putBackupScheduleBody(t, valid(map[string]any{"destination": "backups"}))},
		{"missing directory", putBackupScheduleBody(t, valid(map[string]any{"destination": missingDir}))},
		{"file destination", putBackupScheduleBody(t, valid(map[string]any{"destination": existingFile}))},
		{"retention zero", putBackupScheduleBody(t, valid(map[string]any{"retention_count": 0}))},
		{"retention too high", putBackupScheduleBody(t, valid(map[string]any{"retention_count": 51}))},
		{"retention string", putBackupScheduleBody(t, valid(map[string]any{"retention_count": "5"}))},
	}
	for _, tc := range rejections {
		t.Run(tc.name, func(t *testing.T) {
			before := getBackupSchedule(t, h)
			w := backupScheduleReq(h, "PUT", "/api/backup-schedule", tc.body, testAdminToken)
			if w.Code != http.StatusBadRequest {
				t.Fatalf("status = %d %s, want 400", w.Code, w.Body)
			}
			var body map[string]string
			if err := json.Unmarshal(w.Body.Bytes(), &body); err != nil || body["error"] == "" {
				t.Fatalf("error body = %s (%v)", w.Body, err)
			}
			after := getBackupSchedule(t, h)
			if fmt.Sprintf("%+v", before) != fmt.Sprintf("%+v", after) {
				t.Fatalf("rejected PUT changed schedule: before %+v after %+v", before, after)
			}
		})
	}
}

func TestBackupsListingScan(t *testing.T) {
	h, st := newStorageEnv(t, writeBackupFixtureDir(t, true))
	w := backupScheduleReq(h, "GET", "/api/backups", "", testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("unconfigured GET /api/backups = %d %s", w.Code, w.Body)
	}
	if !strings.Contains(w.Body.String(), `"backups":[]`) {
		t.Fatalf("empty backups body = %s, want []", w.Body)
	}
	empty := decode[backupsJSON](t, w)
	if empty.Directory != "" || len(empty.Backups) != 0 {
		t.Fatalf("empty backups = %+v", empty)
	}

	dest := t.TempDir()
	if err := st.SaveBackupSchedule(context.Background(), store.BackupSchedule{
		Enabled: false, Cadence: store.BackupCadenceDaily, TimeOfDay: "00:00",
		Destination: dest, RetentionCount: 7,
	}); err != nil {
		t.Fatal(err)
	}
	files := map[string]string{
		"sqlaudit-backup-20260101-010203.sqlbackup": "old",
		"sqlaudit-backup-20260102-010203.sqlbackup": "newer!",
		"notes.txt": "ignore",
		"sqlaudit-backup-20260101-010203.sqlbackup.tmp": "ignore",
		"sqlaudit-backup-bad.sqlbackup":                 "ignore",
	}
	for name, content := range files {
		if err := os.WriteFile(filepath.Join(dest, name), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Mkdir(filepath.Join(dest, "sqlaudit-backup-20200101-000000.sqlbackup"), 0o700); err != nil {
		t.Fatal(err)
	}

	w = backupScheduleReq(h, "GET", "/api/backups", "", testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("GET /api/backups = %d %s", w.Code, w.Body)
	}
	got := decode[backupsJSON](t, w)
	if got.Directory != dest || len(got.Backups) != 2 {
		t.Fatalf("listing = %+v", got)
	}
	if got.Backups[0].Name != "sqlaudit-backup-20260102-010203.sqlbackup" ||
		got.Backups[1].Name != "sqlaudit-backup-20260101-010203.sqlbackup" {
		t.Fatalf("order = %+v, want newest first", got.Backups)
	}
	if got.Backups[0].SizeBytes != int64(len("newer!")) || got.Backups[1].SizeBytes != int64(len("old")) {
		t.Fatalf("sizes = %+v", got.Backups)
	}
	for _, b := range got.Backups {
		if _, err := time.Parse(time.RFC3339, b.CreatedAt); err != nil {
			t.Fatalf("created_at %q is not RFC3339: %v", b.CreatedAt, err)
		}
	}

	if err := os.RemoveAll(dest); err != nil {
		t.Fatal(err)
	}
	w = backupScheduleReq(h, "GET", "/api/backups", "", testAdminToken)
	if w.Code != http.StatusBadRequest {
		t.Fatalf("missing destination GET = %d %s, want 400", w.Code, w.Body)
	}
	var errBody map[string]string
	if err := json.Unmarshal(w.Body.Bytes(), &errBody); err != nil || errBody["error"] == "" {
		t.Fatalf("missing destination body = %s (%v)", w.Body, err)
	}
}

type blockingBackupStore struct {
	*store.Store
	started chan struct{}
	release chan struct{}
	once    sync.Once
}

func (b *blockingBackupStore) SnapshotTo(path string) error {
	b.once.Do(func() { close(b.started) })
	<-b.release
	return b.Store.SnapshotTo(path)
}

func TestBackupRunNowHappyPathRetentionAndState(t *testing.T) {
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", backupPass)
	dataDir := writeBackupFixtureDir(t, true)
	st, err := store.Open(filepath.Join(t.TempDir(), "controld.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	seedStore(t, st)
	dest := t.TempDir()
	var logs bytes.Buffer
	clock := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	h := withToken(api.NewHandler(st, slog.New(slog.NewTextHandler(&logs, nil)), testAdminToken,
		api.WithDataDir(dataDir), api.WithClock(func() time.Time { return clock })))

	body := putBackupScheduleBody(t, map[string]any{
		"enabled": false, "cadence": "daily", "weekday": nil,
		"time_of_day": "00:00", "destination": dest, "retention_count": 2,
	})
	if w := backupScheduleReq(h, "PUT", "/api/backup-schedule", body, testAdminToken); w.Code != http.StatusOK {
		t.Fatalf("PUT schedule = %d %s", w.Code, w.Body)
	}
	for _, name := range []string{
		"sqlaudit-backup-20260101-000000.sqlbackup",
		"sqlaudit-backup-20260102-000000.sqlbackup",
		"sqlaudit-backup-20260103-000000.sqlbackup",
	} {
		if err := os.WriteFile(filepath.Join(dest, name), []byte("old-"+name), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(dest, "keep.txt"), []byte("unrelated"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(dest, "subdir"), 0o700); err != nil {
		t.Fatal(err)
	}

	w := backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("POST /api/backups/run = %d %s", w.Code, w.Body)
	}
	resp := decode[backupFileJSON](t, w)
	wantName := "sqlaudit-backup-20260310-120000.sqlbackup"
	if resp.Name != wantName || resp.SizeBytes <= 0 || resp.CreatedAt != "2026-03-10T12:00:00Z" {
		t.Fatalf("run response = %+v", resp)
	}
	if strings.Contains(w.Body.String(), backupPass) {
		t.Fatal("run response leaked the passphrase")
	}

	raw, err := os.ReadFile(filepath.Join(dest, wantName))
	if err != nil {
		t.Fatalf("read created backup: %v", err)
	}
	if int64(len(raw)) != resp.SizeBytes {
		t.Fatalf("size_bytes = %d, file size %d", resp.SizeBytes, len(raw))
	}
	info, err := os.Stat(filepath.Join(dest, wantName))
	if err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS != "windows" && info.Mode().Perm()&0o077 != 0 {
		t.Fatalf("backup permissions = %o, want no group/other access", info.Mode().Perm())
	}
	if !backup.IsEncrypted(raw) {
		t.Fatal("created backup is not encrypted")
	}
	zipData, err := backup.Decrypt(raw, backupPass)
	if err != nil {
		t.Fatalf("decrypt backup: %v", err)
	}
	zr, err := zip.NewReader(bytes.NewReader(zipData), int64(len(zipData)))
	if err != nil {
		t.Fatalf("open decrypted zip: %v", err)
	}
	entries := map[string]bool{}
	for _, f := range zr.File {
		entries[f.Name] = true
	}
	for _, name := range []string{"controld.db", "ca.crt", "ca.key.enc", "master.key", "manifest.json"} {
		if !entries[name] {
			t.Errorf("backup zip missing %q (entries %v)", name, entries)
		}
	}

	// Retention keeps the newest 2 platform files and never touches other files.
	left, err := os.ReadDir(dest)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, e := range left {
		names = append(names, e.Name())
	}
	wantLeft := map[string]bool{
		wantName: true,
		"sqlaudit-backup-20260103-000000.sqlbackup": true,
		"keep.txt": true,
		"subdir":   true,
	}
	if len(names) != len(wantLeft) {
		t.Fatalf("destination entries = %v, want %v", names, wantLeft)
	}
	for _, n := range names {
		if !wantLeft[n] {
			t.Fatalf("unexpected entry %q left in destination (entries %v)", n, names)
		}
	}

	got := getBackupSchedule(t, h)
	if got.LastRunAt == nil || *got.LastRunAt != "2026-03-10T12:00:00Z" || got.LastStatus != "ok" ||
		got.LastError != "" || got.LastFile != wantName || !got.PassphraseConfigured {
		t.Fatalf("schedule state after run = %+v", got)
	}
	listing := decode[backupsJSON](t, backupScheduleReq(h, "GET", "/api/backups", "", testAdminToken))
	if len(listing.Backups) != 2 || listing.Backups[0].Name != wantName {
		t.Fatalf("listing after run = %+v", listing)
	}

	// A failed run records the error but keeps the last successful file.
	if err := os.Remove(filepath.Join(dataDir, "ca.crt")); err != nil {
		t.Fatal(err)
	}
	clock = clock.Add(time.Hour)
	w = backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
	if w.Code != http.StatusInternalServerError {
		t.Fatalf("failed run = %d %s, want 500", w.Code, w.Body)
	}
	var errBody map[string]string
	if err := json.Unmarshal(w.Body.Bytes(), &errBody); err != nil || errBody["error"] != "failed to create backup" {
		t.Fatalf("failed run body = %s (%v)", w.Body, err)
	}
	got = getBackupSchedule(t, h)
	if got.LastRunAt == nil || *got.LastRunAt != "2026-03-10T13:00:00Z" || got.LastStatus != "error" ||
		got.LastError == "" || got.LastFile != wantName {
		t.Fatalf("schedule state after failed run = %+v", got)
	}

	if strings.Contains(logs.String(), backupPass) {
		t.Fatalf("logs leaked the passphrase: %s", logs.String())
	}
}

func TestBackupRunNowErrorsAndConcurrency(t *testing.T) {
	t.Run("destination not configured", func(t *testing.T) {
		t.Setenv("CONTROLD_BACKUP_PASSPHRASE", backupPass)
		h, _ := newStorageEnv(t, writeBackupFixtureDir(t, true))
		w := backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
		if w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"backup destination is not configured"}` {
			t.Fatalf("run without destination = %d %s", w.Code, w.Body)
		}
		got := getBackupSchedule(t, h)
		if got.LastRunAt != nil || got.LastStatus != "" || got.LastFile != "" {
			t.Fatalf("rejected run changed state: %+v", got)
		}
	})

	t.Run("passphrase missing or blank", func(t *testing.T) {
		h, st := newStorageEnv(t, writeBackupFixtureDir(t, true))
		dest := t.TempDir()
		if err := st.SaveBackupSchedule(context.Background(), store.BackupSchedule{
			Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "00:00",
			Destination: dest, RetentionCount: 7,
		}); err != nil {
			t.Fatal(err)
		}
		for _, pass := range []string{"", "   "} {
			t.Setenv("CONTROLD_BACKUP_PASSPHRASE", pass)
			w := backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
			if w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"backup passphrase is not configured"}` {
				t.Fatalf("passphrase %q: %d %s", pass, w.Code, w.Body)
			}
		}
		got := getBackupSchedule(t, h)
		if got.LastRunAt != nil || got.LastStatus != "" || got.LastFile != "" {
			t.Fatalf("rejected run changed state: %+v", got)
		}
		if entries, err := os.ReadDir(dest); err != nil || len(entries) != 0 {
			t.Fatalf("rejected run wrote files: %v (%v)", entries, err)
		}
	})

	t.Run("build failure records error and leaves no partial file", func(t *testing.T) {
		t.Setenv("CONTROLD_BACKUP_PASSPHRASE", backupPass)
		emptyDataDir := t.TempDir() // no ca.crt/ca.key.enc
		h, st := newStorageEnv(t, emptyDataDir)
		dest := t.TempDir()
		if err := st.SaveBackupSchedule(context.Background(), store.BackupSchedule{
			Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "00:00",
			Destination: dest, RetentionCount: 7,
		}); err != nil {
			t.Fatal(err)
		}
		w := backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
		if w.Code != http.StatusInternalServerError || strings.TrimSpace(w.Body.String()) != `{"error":"failed to create backup"}` {
			t.Fatalf("build failure = %d %s, want 500", w.Code, w.Body)
		}
		got := getBackupSchedule(t, h)
		if got.LastRunAt == nil || got.LastStatus != "error" || got.LastError == "" || got.LastFile != "" {
			t.Fatalf("state after build failure = %+v", got)
		}
		if entries, err := os.ReadDir(dest); err != nil || len(entries) != 0 {
			t.Fatalf("failed run left files in destination: %v (%v)", entries, err)
		}
	})

	t.Run("encrypt failure after build cleans temp and staging", func(t *testing.T) {
		// Non-blank but shorter than the minimum passphrase: RunBackup builds
		// the archive, then encryption fails after the destination temp file
		// has been created.
		t.Setenv("CONTROLD_BACKUP_PASSPHRASE", "short")
		dataDir := writeBackupFixtureDir(t, true)
		h, st := newStorageEnv(t, dataDir)
		dest := t.TempDir()
		if err := st.SaveBackupSchedule(context.Background(), store.BackupSchedule{
			Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "00:00",
			Destination: dest, RetentionCount: 7,
		}); err != nil {
			t.Fatal(err)
		}
		w := backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
		if w.Code != http.StatusInternalServerError || strings.TrimSpace(w.Body.String()) != `{"error":"failed to create backup"}` {
			t.Fatalf("encrypt failure = %d %s, want 500 failed to create backup", w.Code, w.Body)
		}
		if entries, err := os.ReadDir(dest); err != nil || len(entries) != 0 {
			t.Fatalf("failed run left files in destination: %v (%v)", entries, err)
		}
		if got := stagingDirs(t, dataDir); len(got) != 0 {
			t.Fatalf("failed run left staging dirs: %v", got)
		}
		got := getBackupSchedule(t, h)
		if got.LastRunAt == nil || got.LastStatus != "error" || got.LastError == "" || got.LastFile != "" {
			t.Fatalf("state after encrypt failure = %+v", got)
		}
		if strings.Contains(got.LastError, "short") {
			t.Fatalf("last_error leaks the passphrase: %q", got.LastError)
		}
	})

	t.Run("concurrent run returns 409", func(t *testing.T) {
		t.Setenv("CONTROLD_BACKUP_PASSPHRASE", backupPass)
		dataDir := writeBackupFixtureDir(t, true)
		st, err := store.Open(filepath.Join(t.TempDir(), "controld.db"))
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = st.Close() })
		dest := t.TempDir()
		if err := st.SaveBackupSchedule(context.Background(), store.BackupSchedule{
			Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "00:00",
			Destination: dest, RetentionCount: 7,
		}); err != nil {
			t.Fatal(err)
		}
		bs := &blockingBackupStore{Store: st, started: make(chan struct{}), release: make(chan struct{})}
		now := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
		h := withToken(api.NewHandler(bs, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken,
			api.WithDataDir(dataDir), api.WithClock(func() time.Time { return now })))
		done := make(chan *httptest.ResponseRecorder, 1)
		go func() {
			done <- backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
		}()
		select {
		case <-bs.started:
		case <-time.After(10 * time.Second):
			close(bs.release)
			t.Fatal("first backup never started")
		}
		w := backupScheduleReq(h, "POST", "/api/backups/run", "", testAdminToken)
		if w.Code != http.StatusConflict || strings.TrimSpace(w.Body.String()) != `{"error":"a backup is already running"}` {
			t.Fatalf("concurrent run = %d %s, want 409", w.Code, w.Body)
		}
		close(bs.release)
		first := <-done
		if first.Code != http.StatusOK {
			t.Fatalf("first backup = %d %s", first.Code, first.Body)
		}
	})
}
