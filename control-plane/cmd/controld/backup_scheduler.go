package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

const backupScheduleInterval = time.Minute

// backupScheduler runs due scheduled backups on a minute ticker. It shares the
// API's run lock so a manual run and a scheduled run never overlap.
type backupScheduler struct {
	Store   *store.Store
	DataDir string
	Log     *slog.Logger
	Now     func() time.Time
	// Passphrase returns the backup passphrase; nil reads CONTROLD_BACKUP_PASSPHRASE.
	Passphrase func() string
	// Hub receives backup lifecycle events; nil disables publishing.
	Hub *stream.Hub
}

func (s *backupScheduler) logger() *slog.Logger {
	if s.Log != nil {
		return s.Log
	}
	return slog.Default()
}

func (s *backupScheduler) now() time.Time {
	if s.Now != nil {
		return s.Now()
	}
	return time.Now()
}

func (s *backupScheduler) passphrase() string {
	if s.Passphrase != nil {
		return s.Passphrase()
	}
	return os.Getenv("CONTROLD_BACKUP_PASSPHRASE")
}

// backupScheduleDue reports whether sc should run at now in the platform zone
// loc. Due is decided by local wall-clock and the current local date, matching
// reportScheduleDue: after the scheduled minute on the right day/weekday and
// not already run on that local date (including failed attempts). Missed
// periods run once on the next tick later the same local date; a repeated
// fall-back hour runs only once because the local date is the same.
func backupScheduleDue(sc store.BackupSchedule, now time.Time, loc *time.Location) bool {
	if !sc.Enabled {
		return false
	}
	hour, minute, err := parseTimeOfDay(sc.TimeOfDay)
	if err != nil {
		return false
	}
	local := now.In(loc)
	if sc.Cadence == store.BackupCadenceWeekly {
		if sc.Weekday == nil || int(local.Weekday()) != *sc.Weekday {
			return false
		}
	}
	if local.Hour()*60+local.Minute() < hour*60+minute {
		return false
	}
	if sc.LastRunAt != nil {
		last := sc.LastRunAt.In(loc)
		ly, lm, ld := last.Date()
		y, m, d := local.Date()
		if ly == y && lm == m && ld == d {
			return false
		}
	}
	return true
}

func (s *backupScheduler) recordFailure(ctx context.Context, sc store.BackupSchedule, now time.Time, cause error) error {
	msg := cause.Error()
	if r := []rune(msg); len(r) > 500 {
		msg = string(r[:500])
	}
	at := now.UTC()
	state := store.BackupRunState{
		LastRunAt: &at, LastStatus: "error", LastError: msg, LastFile: sc.LastFile,
	}
	if err := s.Store.SaveBackupScheduleState(ctx, state); err != nil {
		return fmt.Errorf("record backup schedule failure: %w", err)
	}
	if s.Hub != nil {
		s.Hub.Publish("backup.failed", map[string]any{
			"status": "error", "file": sc.LastFile, "error": msg, "last_run_at": at.Format(time.RFC3339),
		})
	}
	return nil
}

// runBackupSchedulesOnce runs the configured backup schedule when it is due.
// A failed run is recorded and never stops future ticks.
func runBackupSchedulesOnce(ctx context.Context, s *backupScheduler) error {
	sc, err := s.Store.LoadBackupSchedule(ctx)
	if err != nil {
		return fmt.Errorf("load backup schedule: %w", err)
	}
	loc, _, err := reports.PlatformLocation(ctx, s.Store, s.logger())
	if err != nil {
		return fmt.Errorf("read platform time zone: %w", err)
	}
	now := s.now()
	if !backupScheduleDue(sc, now, loc) {
		return nil
	}
	dest := strings.TrimSpace(sc.Destination)
	if dest == "" {
		cause := api.ErrBackupDestinationMissing
		if err := s.recordFailure(ctx, sc, now, cause); err != nil {
			return err
		}
		s.logger().ErrorContext(ctx, "scheduled backup failed", "error", cause)
		return nil
	}
	pass := s.passphrase()
	if strings.TrimSpace(pass) == "" {
		cause := api.ErrBackupPassphraseMissing
		if err := s.recordFailure(ctx, sc, now, cause); err != nil {
			return err
		}
		s.logger().ErrorContext(ctx, "scheduled backup failed", "error", cause)
		return nil
	}
	res, err := api.RunBackup(ctx, s.Store, s.DataDir, dest, sc.RetentionCount, pass, now, s.logger(), s.Hub)
	switch {
	case err == nil:
		s.logger().InfoContext(ctx, "scheduled backup created", "file", res.Name, "size_bytes", res.SizeBytes)
	case errors.Is(err, api.ErrBackupAlreadyRunning):
		// Another backup is running; the next tick retries while still due.
	case errors.Is(err, api.ErrBackupPassphraseMissing), errors.Is(err, api.ErrBackupDestinationMissing):
		if recErr := s.recordFailure(ctx, sc, now, err); recErr != nil {
			return recErr
		}
		s.logger().ErrorContext(ctx, "scheduled backup failed", "error", err)
	default:
		// RunBackup already recorded the error in the schedule state.
		s.logger().ErrorContext(ctx, "scheduled backup failed", "error", err)
	}
	return nil
}

func runBackupSchedulerLoop(ctx context.Context, s *backupScheduler, interval time.Duration) {
	if interval <= 0 {
		interval = backupScheduleInterval
	}
	run := func() {
		if err := runBackupSchedulesOnce(ctx, s); err != nil && !errors.Is(err, context.Canceled) {
			s.logger().ErrorContext(ctx, "backup scheduler failed", "error", err)
		}
	}
	run()
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			run()
		}
	}
}
