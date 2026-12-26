package store

import (
	"context"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func openBackupScheduleStore(t *testing.T) *Store {
	t.Helper()
	st, err := Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return st
}

func backupWeekday(v int) *int { return &v }

func TestBackupSchedulePersistence(t *testing.T) {
	ctx := context.Background()
	st := openBackupScheduleStore(t)

	got, err := st.LoadBackupSchedule(ctx)
	if err != nil {
		t.Fatalf("load fresh schedule: %v", err)
	}
	if got.Enabled || got.Cadence != BackupCadenceDaily || got.Weekday != nil ||
		got.TimeOfDay != DefaultBackupTimeOfDay || got.Destination != "" ||
		got.RetentionCount != DefaultBackupRetentionCount ||
		got.LastRunAt != nil || got.LastStatus != "" || got.LastError != "" || got.LastFile != "" {
		t.Fatalf("fresh schedule = %+v", got)
	}

	dest := t.TempDir()
	want := BackupSchedule{
		Enabled: true, Cadence: BackupCadenceWeekly, Weekday: backupWeekday(3),
		TimeOfDay: "02:30", Destination: dest, RetentionCount: 4,
	}
	if err := st.SaveBackupSchedule(ctx, want); err != nil {
		t.Fatalf("save schedule: %v", err)
	}
	got, err = st.LoadBackupSchedule(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if !got.Enabled || got.Cadence != BackupCadenceWeekly || got.Weekday == nil || *got.Weekday != 3 ||
		got.TimeOfDay != "02:30" || got.Destination != dest || got.RetentionCount != 4 {
		t.Fatalf("saved schedule = %+v", got)
	}
	// State is independent from the schedule configuration.
	if got.LastRunAt != nil || got.LastStatus != "" || got.LastFile != "" {
		t.Fatalf("fresh state = %+v", got)
	}

	ran := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	if err := st.SaveBackupScheduleState(ctx, BackupRunState{
		LastRunAt: &ran, LastStatus: "ok", LastError: "", LastFile: "sqlaudit-backup-20260310-120000.sqlbackup",
	}); err != nil {
		t.Fatalf("save state: %v", err)
	}
	got, err = st.LoadBackupSchedule(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if got.LastRunAt == nil || !got.LastRunAt.Equal(ran) || got.LastStatus != "ok" ||
		got.LastError != "" || got.LastFile != "sqlaudit-backup-20260310-120000.sqlbackup" {
		t.Fatalf("state = %+v", got)
	}
	if got.Destination != dest || got.RetentionCount != 4 {
		t.Fatalf("state overwrote config: %+v", got)
	}

	// A failed run replaces state but keeps the last successful file.
	failedAt := ran.Add(24 * time.Hour)
	if err := st.SaveBackupScheduleState(ctx, BackupRunState{
		LastRunAt: &failedAt, LastStatus: "error", LastError: "boom", LastFile: got.LastFile,
	}); err != nil {
		t.Fatal(err)
	}
	got, err = st.LoadBackupSchedule(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if got.LastRunAt == nil || !got.LastRunAt.Equal(failedAt) || got.LastStatus != "error" ||
		got.LastError != "boom" || got.LastFile != "sqlaudit-backup-20260310-120000.sqlbackup" {
		t.Fatalf("failed state = %+v", got)
	}

	// Saving the schedule again keeps the stored run state.
	want.Enabled = false
	want.Cadence = BackupCadenceDaily
	want.Weekday = nil
	if err := st.SaveBackupSchedule(ctx, want); err != nil {
		t.Fatal(err)
	}
	got, err = st.LoadBackupSchedule(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if got.Enabled || got.Weekday != nil || got.LastStatus != "error" || got.LastFile == "" {
		t.Fatalf("resaved schedule = %+v", got)
	}
}

func TestBackupScheduleValidationLeavesStoredUnchanged(t *testing.T) {
	ctx := context.Background()
	st := openBackupScheduleStore(t)
	dest := t.TempDir()
	base := BackupSchedule{
		Enabled: true, Cadence: BackupCadenceDaily, TimeOfDay: "03:00",
		Destination: dest, RetentionCount: 7,
	}
	if err := st.SaveBackupSchedule(ctx, base); err != nil {
		t.Fatal(err)
	}
	cases := []struct {
		name string
		mut  func(*BackupSchedule)
	}{
		{"empty cadence", func(s *BackupSchedule) { s.Cadence = "" }},
		{"bad cadence", func(s *BackupSchedule) { s.Cadence = "hourly" }},
		{"weekly missing weekday", func(s *BackupSchedule) { s.Cadence = BackupCadenceWeekly; s.Weekday = nil }},
		{"daily with weekday", func(s *BackupSchedule) { s.Cadence = BackupCadenceDaily; s.Weekday = backupWeekday(1) }},
		{"weekday too high", func(s *BackupSchedule) {
			s.Cadence = BackupCadenceWeekly
			s.Weekday = backupWeekday(7)
		}},
		{"weekday negative", func(s *BackupSchedule) {
			s.Cadence = BackupCadenceWeekly
			s.Weekday = backupWeekday(-1)
		}},
		{"bad time format", func(s *BackupSchedule) { s.TimeOfDay = "3:00" }},
		{"bad time hour", func(s *BackupSchedule) { s.TimeOfDay = "24:00" }},
		{"bad time minute", func(s *BackupSchedule) { s.TimeOfDay = "03:60" }},
		{"empty destination", func(s *BackupSchedule) { s.Destination = "  " }},
		{"relative destination", func(s *BackupSchedule) { s.Destination = "backups" }},
		{"retention zero", func(s *BackupSchedule) { s.RetentionCount = 0 }},
		{"retention too high", func(s *BackupSchedule) { s.RetentionCount = 51 }},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			bad := base
			tc.mut(&bad)
			err := st.SaveBackupSchedule(ctx, bad)
			if err == nil || !errors.Is(err, ErrInvalidBackupSchedule) {
				t.Fatalf("save = %v, want ErrInvalidBackupSchedule", err)
			}
			got, err := st.LoadBackupSchedule(ctx)
			if err != nil {
				t.Fatal(err)
			}
			if !got.Enabled || got.Cadence != BackupCadenceDaily || got.TimeOfDay != base.TimeOfDay ||
				got.Destination != base.Destination || got.RetentionCount != base.RetentionCount || got.Weekday != nil {
				t.Fatalf("rejected save changed stored schedule: %+v", got)
			}
		})
	}
}

