package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"time"
)

const (
	BackupCadenceDaily  = "daily"
	BackupCadenceWeekly = "weekly"

	DefaultBackupRetentionCount = 7
	MinBackupRetentionCount     = 1
	MaxBackupRetentionCount     = 50
	DefaultBackupTimeOfDay      = "00:00"

	backupScheduleKey = "backup.schedule"
	backupStateKey    = "backup.state"
)

var (
	// ErrInvalidBackupSchedule is wrapped by every backup schedule validation failure.
	ErrInvalidBackupSchedule = errors.New("invalid backup schedule")
)

// BackupSchedule is the persisted backup configuration and its last run state.
// Last* fields are kept in a separate settings row so saving the configuration
// never loses a scheduler run state (and vice versa).
type BackupSchedule struct {
	Enabled        bool   `json:"enabled"`
	Cadence        string `json:"cadence"`
	Weekday        *int   `json:"weekday"`
	TimeOfDay      string `json:"time_of_day"`
	Destination    string `json:"destination"`
	RetentionCount int    `json:"retention_count"`

	LastRunAt  *time.Time `json:"-"`
	LastStatus string     `json:"-"`
	LastError  string     `json:"-"`
	LastFile   string     `json:"-"`
}

// BackupRunState is the outcome of the last backup run attempt.
type BackupRunState struct {
	LastRunAt  *time.Time
	LastStatus string
	LastError  string
	LastFile   string
}

type backupScheduleState struct {
	LastRunAt  *string `json:"last_run_at,omitempty"`
	LastStatus string  `json:"last_status,omitempty"`
	LastError  string  `json:"last_error,omitempty"`
	LastFile   string  `json:"last_file,omitempty"`
}

func invalidBackupSchedule(format string, args ...any) error {
	return fmt.Errorf("%w: %s", ErrInvalidBackupSchedule, fmt.Sprintf(format, args...))
}

func validBackupTimeOfDay(v string) bool {
	if len(v) != 5 || v[2] != ':' {
		return false
	}
	_, err := time.Parse("15:04", v)
	return err == nil
}

// ValidateBackupSchedule trims and validates sc in place. It does not touch the
// filesystem: checking that the destination exists and is writable is the
// caller's responsibility.
func ValidateBackupSchedule(sc *BackupSchedule) error {
	sc.Cadence = strings.TrimSpace(sc.Cadence)
	sc.TimeOfDay = strings.TrimSpace(sc.TimeOfDay)
	sc.Destination = strings.TrimSpace(sc.Destination)
	switch sc.Cadence {
	case BackupCadenceDaily, BackupCadenceWeekly:
	default:
		return invalidBackupSchedule("cadence must be daily or weekly")
	}
	if sc.Cadence == BackupCadenceWeekly {
		if sc.Weekday == nil {
			return invalidBackupSchedule("weekday is required for weekly cadence")
		}
	} else if sc.Weekday != nil {
		return invalidBackupSchedule("weekday must be null for daily cadence")
	}
	if sc.Weekday != nil && (*sc.Weekday < 0 || *sc.Weekday > 6) {
		return invalidBackupSchedule("weekday must be between 0 and 6")
	}
	if !validBackupTimeOfDay(sc.TimeOfDay) {
		return invalidBackupSchedule("time_of_day must be HH:MM")
	}
	if sc.Destination == "" {
		return invalidBackupSchedule("destination is required")
	}
	if !filepath.IsAbs(sc.Destination) {
		return invalidBackupSchedule("destination must be an absolute path")
	}
	if sc.RetentionCount < MinBackupRetentionCount || sc.RetentionCount > MaxBackupRetentionCount {
		return invalidBackupSchedule("retention_count must be between %d and %d", MinBackupRetentionCount, MaxBackupRetentionCount)
	}
	return nil
}

// LoadBackupSchedule returns the stored backup schedule merged with its last
// run state. An unconfigured store returns a disabled daily schedule with the
// default retention count and empty state.
func (s *Store) LoadBackupSchedule(ctx context.Context) (BackupSchedule, error) {
	out := BackupSchedule{
		Cadence:        BackupCadenceDaily,
		TimeOfDay:      DefaultBackupTimeOfDay,
		RetentionCount: DefaultBackupRetentionCount,
	}
	var raw string
	err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, backupScheduleKey).Scan(&raw)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return BackupSchedule{}, fmt.Errorf("read backup schedule: %w", err)
	}
	if err == nil && strings.TrimSpace(raw) != "" {
		if err := json.Unmarshal([]byte(raw), &out); err != nil {
			return BackupSchedule{}, fmt.Errorf("decode backup schedule: %w", err)
		}
	}
	if out.Cadence == "" {
		out.Cadence = BackupCadenceDaily
	}
	if out.TimeOfDay == "" {
		out.TimeOfDay = DefaultBackupTimeOfDay
	}
	if out.RetentionCount < MinBackupRetentionCount || out.RetentionCount > MaxBackupRetentionCount {
		out.RetentionCount = DefaultBackupRetentionCount
	}
	if out.Cadence == BackupCadenceDaily {
		out.Weekday = nil
	}

	var stateRaw string
	err = s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, backupStateKey).Scan(&stateRaw)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return BackupSchedule{}, fmt.Errorf("read backup schedule state: %w", err)
	}
	if err == nil && strings.TrimSpace(stateRaw) != "" {
		var state backupScheduleState
		if err := json.Unmarshal([]byte(stateRaw), &state); err != nil {
			return BackupSchedule{}, fmt.Errorf("decode backup schedule state: %w", err)
		}
		out.LastStatus = state.LastStatus
		out.LastError = state.LastError
		out.LastFile = state.LastFile
		if state.LastRunAt != nil && strings.TrimSpace(*state.LastRunAt) != "" {
			t, err := time.Parse(time.RFC3339Nano, *state.LastRunAt)
			if err != nil {
				return BackupSchedule{}, fmt.Errorf("parse backup last_run_at: %w", err)
			}
			out.LastRunAt = &t
		}
	}
	return out, nil
}

// SaveBackupSchedule validates and stores the schedule configuration without
// touching the last run state.
func (s *Store) SaveBackupSchedule(ctx context.Context, sc BackupSchedule) error {
	if err := ValidateBackupSchedule(&sc); err != nil {
		return err
	}
	raw, err := json.Marshal(sc)
	if err != nil {
		return fmt.Errorf("encode backup schedule: %w", err)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, backupScheduleKey, string(raw)); err != nil {
		return fmt.Errorf("save backup schedule: %w", err)
	}
	return nil
}

// SaveBackupScheduleState records the outcome of the last backup run attempt.
func (s *Store) SaveBackupScheduleState(ctx context.Context, state BackupRunState) error {
	out := backupScheduleState{
		LastStatus: state.LastStatus,
		LastError:  state.LastError,
		LastFile:   state.LastFile,
	}
	if state.LastRunAt != nil {
		v := state.LastRunAt.UTC().Format(time.RFC3339Nano)
		out.LastRunAt = &v
	}
	raw, err := json.Marshal(out)
	if err != nil {
		return fmt.Errorf("encode backup schedule state: %w", err)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, backupStateKey, string(raw)); err != nil {
		return fmt.Errorf("save backup schedule state: %w", err)
	}
	return nil
}
