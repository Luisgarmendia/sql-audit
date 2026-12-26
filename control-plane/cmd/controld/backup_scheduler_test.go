package main

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/backup"
	"github.com/sqlaudit/control-plane/internal/store"
)

const schedulerBackupPass = "scheduler backup passphrase"

func writeSchedulerBackupDataDir(t *testing.T) string {
	t.Helper()
	dir := t.TempDir()
	for name, content := range map[string]string{
		"ca.crt":     "CA-CERT-PEM",
		"ca.key.enc": "ENCRYPTED-CA-KEY",
	} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	return dir
}

func newTestBackupScheduler(st *store.Store, dataDir string, now *time.Time) *backupScheduler {
	return &backupScheduler{
		Store: st, DataDir: dataDir,
		Log: slog.New(slog.NewTextHandler(io.Discard, nil)),
		Now: func() time.Time { return *now },
	}
}

func TestBackupScheduleDueDailyWeeklyAndDST(t *testing.T) {
	tg, err := time.LoadLocation("America/Tegucigalpa")
	if err != nil {
		t.Fatal(err)
	}
	daily := store.BackupSchedule{Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "09:00"}
	ran := time.Date(2026, 3, 2, 15, 0, 0, 0, time.UTC) // 09:00 local
	for _, tc := range []struct {
		name string
		at   time.Time
		last *time.Time
		want bool
	}{
		{"before local 09:00", time.Date(2026, 3, 2, 14, 59, 0, 0, time.UTC), nil, false},
		{"at local 09:00", ran, nil, true},
		{"after local 09:00", time.Date(2026, 3, 2, 16, 0, 0, 0, time.UTC), nil, true},
		{"already ran this local date", time.Date(2026, 3, 2, 16, 0, 0, 0, time.UTC), &ran, false},
		{"next local date due", time.Date(2026, 3, 3, 15, 0, 0, 0, time.UTC), &ran, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := daily
			s.LastRunAt = tc.last
			if got := backupScheduleDue(s, tc.at, tg); got != tc.want {
				t.Fatalf("due = %v, want %v", got, tc.want)
			}
		})
	}
	monday := 1
	weekly := store.BackupSchedule{
		Enabled: true, Cadence: store.BackupCadenceWeekly, Weekday: &monday, TimeOfDay: "09:00",
	}
	if !backupScheduleDue(weekly, time.Date(2026, 3, 2, 15, 0, 0, 0, time.UTC), tg) {
		t.Fatal("weekly Monday 09:00 local should be due")
	}
	if backupScheduleDue(weekly, time.Date(2026, 3, 3, 15, 0, 0, 0, time.UTC), tg) {
		t.Fatal("weekly Monday schedule was due on Tuesday")
	}
	disabled := daily
	disabled.Enabled = false
	if backupScheduleDue(disabled, time.Date(2026, 3, 2, 16, 0, 0, 0, time.UTC), tg) {
		t.Fatal("disabled schedule was due")
	}
	if backupScheduleDue(store.BackupSchedule{Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "bad"}, ran, tg) {
		t.Fatal("invalid time_of_day was due")
	}

	ny, err := time.LoadLocation("America/New_York")
	if err != nil {
		t.Fatal(err)
	}
	spring := store.BackupSchedule{Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "02:30"}
	if backupScheduleDue(spring, time.Date(2026, 3, 8, 1, 59, 0, 0, ny), ny) {
		t.Fatal("02:30 schedule was due at 01:59 on spring-forward day")
	}
	if !backupScheduleDue(spring, time.Date(2026, 3, 8, 3, 0, 0, 0, ny), ny) {
		t.Fatal("02:30 schedule was not due at 03:00 on spring-forward day")
	}
	if !backupScheduleDue(spring, time.Date(2026, 3, 8, 5, 0, 0, 0, ny), ny) {
		t.Fatal("missed 02:30 schedule was not due later the same local day")
	}

	fall := store.BackupSchedule{Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "01:30"}
	first := time.Date(2026, 11, 1, 5, 30, 0, 0, time.UTC) // 01:30 EDT
	if !backupScheduleDue(fall, first, ny) {
		t.Fatal("fall-back first 01:30 should be due")
	}
	fall.LastRunAt = &first
	second := time.Date(2026, 11, 1, 6, 30, 0, 0, time.UTC) // repeated 01:30 EST
	if backupScheduleDue(fall, second, ny) {
		t.Fatal("fall-back repeated 01:30 ran twice in the same local period")
	}
}

func TestBackupSchedulerRunsDueRetentionAndFailure(t *testing.T) {
	ctx := context.Background()
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", schedulerBackupPass)
	st, dir := openSchedulerStore(t)
	dataDir := writeSchedulerBackupDataDir(t)
	dest := filepath.Join(dir, "backups")
	if err := os.MkdirAll(dest, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveTimeZone(ctx, "America/Tegucigalpa"); err != nil {
		t.Fatal(err)
	}
	// 15:00 UTC is 09:00 in America/Tegucigalpa.
	firstRun := time.Date(2026, 3, 2, 15, 0, 0, 0, time.UTC)
	if err := st.SaveBackupSchedule(ctx, store.BackupSchedule{
		Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "09:00",
		Destination: dest, RetentionCount: 2,
	}); err != nil {
		t.Fatal(err)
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

	clock := firstRun
	sched := newTestBackupScheduler(st, dataDir, &clock)
	if err := runBackupSchedulesOnce(ctx, sched); err != nil {
		t.Fatalf("run once: %v", err)
	}
	wantName := "sqlaudit-backup-20260302-150000.sqlbackup"
	got, err := st.LoadBackupSchedule(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if got.LastRunAt == nil || !got.LastRunAt.Equal(firstRun) || got.LastStatus != "ok" ||
		got.LastError != "" || got.LastFile != wantName {
		t.Fatalf("state after first run = %+v", got)
	}
	assertBackupDecrypts(t, filepath.Join(dest, wantName), schedulerBackupPass)
	assertBackupDirEntries(t, dest, wantName, "sqlaudit-backup-20260103-000000.sqlbackup", "keep.txt")

	// Later the same local date does not run again.
	clock = firstRun.Add(time.Hour)
	if err := runBackupSchedulesOnce(ctx, sched); err != nil {
		t.Fatal(err)
	}
	got, _ = st.LoadBackupSchedule(ctx)
	if got.LastRunAt == nil || !got.LastRunAt.Equal(firstRun) {
		t.Fatalf("ran twice on the same local date: %+v", got)
	}

	// Next local day runs and prunes the previous newest.
	clock = time.Date(2026, 3, 3, 15, 0, 0, 0, time.UTC)
	if err := runBackupSchedulesOnce(ctx, sched); err != nil {
		t.Fatal(err)
	}
	secondName := "sqlaudit-backup-20260303-150000.sqlbackup"
	got, _ = st.LoadBackupSchedule(ctx)
	if got.LastStatus != "ok" || got.LastFile != secondName || !got.LastRunAt.Equal(clock) {
		t.Fatalf("state after second run = %+v", got)
	}
	assertBackupDirEntries(t, dest, secondName, wantName, "keep.txt")

	// Missing passphrase records an error, keeps the previous file and does not stop ticking.
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", "  ")
	clock = time.Date(2026, 3, 4, 15, 0, 0, 0, time.UTC)
	if err := runBackupSchedulesOnce(ctx, sched); err != nil {
		t.Fatalf("run once with missing passphrase returned error: %v", err)
	}
	got, _ = st.LoadBackupSchedule(ctx)
	if got.LastRunAt == nil || !got.LastRunAt.Equal(clock) || got.LastStatus != "error" ||
		!strings.Contains(got.LastError, "not configured") || got.LastFile != secondName {
		t.Fatalf("state after missing passphrase = %+v", got)
	}
	if entries, err := os.ReadDir(dest); err != nil || len(entries) != 3 {
		t.Fatalf("missing passphrase changed destination: %v (%v)", entries, err)
	}

	// Restoring the passphrase lets the next scheduled period recover.
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", schedulerBackupPass)
	clock = time.Date(2026, 3, 5, 15, 0, 0, 0, time.UTC)
	if err := runBackupSchedulesOnce(ctx, sched); err != nil {
		t.Fatal(err)
	}
	thirdName := "sqlaudit-backup-20260305-150000.sqlbackup"
	got, _ = st.LoadBackupSchedule(ctx)
	if got.LastStatus != "ok" || got.LastError != "" || got.LastFile != thirdName || !got.LastRunAt.Equal(clock) {
		t.Fatalf("state after recovery = %+v", got)
	}
	assertBackupDirEntries(t, dest, thirdName, secondName, "keep.txt")
}

func TestBackupSchedulerFailureRecordedAndLoopContinues(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", schedulerBackupPass)
	st, dir := openSchedulerStore(t)
	dataDir := filepath.Join(dir, "data")
	if err := os.MkdirAll(dataDir, 0o700); err != nil {
		t.Fatal(err)
	}
	dest := filepath.Join(dir, "backups")
	if err := os.MkdirAll(dest, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveBackupSchedule(ctx, store.BackupSchedule{
		Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "09:00",
		Destination: dest, RetentionCount: 7,
	}); err != nil {
		t.Fatal(err)
	}
	var clockNano atomic.Int64
	clockNano.Store(time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC).UnixNano())
	sched := &backupScheduler{
		Store: st, DataDir: dataDir,
		Log: slog.New(slog.NewTextHandler(io.Discard, nil)),
		Now: func() time.Time { return time.Unix(0, clockNano.Load()).UTC() },
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		runBackupSchedulerLoop(ctx, sched, 5*time.Millisecond)
	}()
	waitFor := func(desc string, want func(store.BackupSchedule) bool) store.BackupSchedule {
		t.Helper()
		deadline := time.Now().Add(5 * time.Second)
		for time.Now().Before(deadline) {
			sc, err := st.LoadBackupSchedule(ctx)
			if err == nil && want(sc) {
				return sc
			}
			time.Sleep(5 * time.Millisecond)
		}
		sc, _ := st.LoadBackupSchedule(ctx)
		t.Fatalf("timed out waiting for %s; last state %+v", desc, sc)
		return store.BackupSchedule{}
	}

	// The data directory lacks CA files, so the run fails and records the error.
	failed := waitFor("recorded failure", func(sc store.BackupSchedule) bool {
		return sc.LastStatus == "error" && sc.LastError != ""
	})
	if failed.LastRunAt == nil || !failed.LastRunAt.Equal(time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)) {
		t.Fatalf("failure last_run_at = %v", failed.LastRunAt)
	}
	if entries, err := os.ReadDir(dest); err != nil || len(entries) != 0 {
		t.Fatalf("failed run wrote files: %v (%v)", entries, err)
	}

	// Fix the data directory and move to the next local day: the loop keeps
	// ticking after the failure and succeeds.
	for name, content := range map[string]string{"ca.crt": "CA-CERT-PEM", "ca.key.enc": "ENCRYPTED-CA-KEY"} {
		if err := os.WriteFile(filepath.Join(dataDir, name), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	clockNano.Store(time.Date(2026, 3, 3, 9, 0, 0, 0, time.UTC).UnixNano())
	ok := waitFor("successful run", func(sc store.BackupSchedule) bool {
		return sc.LastStatus == "ok" && sc.LastFile != ""
	})
	if ok.LastError != "" || ok.LastFile != "sqlaudit-backup-20260303-090000.sqlbackup" {
		t.Fatalf("recovered state = %+v", ok)
	}
	cancel()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("backup scheduler loop did not stop after cancel")
	}
}

func assertBackupDecrypts(t *testing.T, path, passphrase string) {
	t.Helper()
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read backup %s: %v", path, err)
	}
	zipData, err := backup.Decrypt(raw, passphrase)
	if err != nil {
		t.Fatalf("decrypt backup %s: %v", path, err)
	}
	zr, err := zip.NewReader(bytes.NewReader(zipData), int64(len(zipData)))
	if err != nil {
		t.Fatalf("open decrypted zip %s: %v", path, err)
	}
	var manifest map[string]json.RawMessage
	foundDB := false
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatal(err)
		}
		data, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatal(err)
		}
		if f.Name == "controld.db" {
			foundDB = len(data) > 0
		}
		if f.Name == "manifest.json" {
			if err := json.Unmarshal(data, &manifest); err != nil {
				t.Fatalf("manifest: %v", err)
			}
		}
	}
	if !foundDB {
		t.Fatal("backup archive has no controld.db")
	}
	if len(manifest["files"]) == 0 {
		t.Fatal("backup manifest has no files")
	}
}

func assertBackupDirEntries(t *testing.T, dir string, want ...string) {
	t.Helper()
	entries, err := os.ReadDir(dir)
	if err != nil {
		t.Fatal(err)
	}
	got := map[string]bool{}
	for _, e := range entries {
		got[e.Name()] = true
	}
	wantSet := map[string]bool{}
	for _, name := range want {
		wantSet[name] = true
	}
	if len(got) != len(wantSet) {
		t.Fatalf("entries in %s = %v, want %v", dir, got, wantSet)
	}
	for name := range wantSet {
		if !got[name] {
			t.Fatalf("missing %s in %s (entries %v)", name, dir, got)
		}
	}
}
