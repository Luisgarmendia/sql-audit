package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"os"
	"strconv"
	"time"
)

const (
	// DefaultRetentionDays is used when retention_days has not been stored yet.
	DefaultRetentionDays = 90
	// RetentionDeleteBatch is the default rows-per-transaction deleted by retention.
	RetentionDeleteBatch = 5000

	retentionDaysKey = "retention_days"
)

// StorageStats returns the event count, database and WAL file sizes, and the
// oldest and newest event timestamps (nil when there are no events).
func (s *Store) StorageStats(ctx context.Context) (events int64, dbBytes, walBytes int64, oldest, newest *time.Time, err error) {
	var oldestRaw, newestRaw sql.NullString
	if err := s.db.QueryRowContext(ctx,
		`SELECT COUNT(*), MIN(occurred_at), MAX(occurred_at) FROM audit_events`).
		Scan(&events, &oldestRaw, &newestRaw); err != nil {
		return 0, 0, 0, nil, nil, fmt.Errorf("storage stats: %w", err)
	}
	if oldestRaw.Valid {
		t, err := time.Parse(timeLayout, oldestRaw.String)
		if err != nil {
			return 0, 0, 0, nil, nil, fmt.Errorf("parse oldest event time: %w", err)
		}
		oldest = &t
	}
	if newestRaw.Valid {
		t, err := time.Parse(timeLayout, newestRaw.String)
		if err != nil {
			return 0, 0, 0, nil, nil, fmt.Errorf("parse newest event time: %w", err)
		}
		newest = &t
	}
	path, err := s.dbFilePath(ctx)
	if err != nil {
		return 0, 0, 0, nil, nil, err
	}
	if path != "" && path != ":memory:" {
		if info, statErr := os.Stat(path); statErr == nil {
			dbBytes = info.Size()
		} else if !errors.Is(statErr, os.ErrNotExist) {
			return 0, 0, 0, nil, nil, fmt.Errorf("stat database %s: %w", path, statErr)
		}
		if info, statErr := os.Stat(path + "-wal"); statErr == nil {
			walBytes = info.Size()
		} else if !errors.Is(statErr, os.ErrNotExist) {
			return 0, 0, 0, nil, nil, fmt.Errorf("stat wal %s-wal: %w", path, statErr)
		}
	}
	return events, dbBytes, walBytes, oldest, newest, nil
}

func (s *Store) dbFilePath(ctx context.Context) (string, error) {
	rows, err := s.db.QueryContext(ctx, `PRAGMA database_list`)
	if err != nil {
		return "", fmt.Errorf("read database path: %w", err)
	}
	defer rows.Close()
	for rows.Next() {
		var seq int
		var name string
		var file sql.NullString
		if err := rows.Scan(&seq, &name, &file); err != nil {
			return "", fmt.Errorf("scan database path: %w", err)
		}
		if name == "main" {
			if file.Valid {
				return file.String, nil
			}
			return "", nil
		}
	}
	if err := rows.Err(); err != nil {
		return "", fmt.Errorf("iterate database path: %w", err)
	}
	return "", nil
}

// RetentionDays returns the configured retention window in days; 0 keeps
// events forever. When no setting is stored yet it returns DefaultRetentionDays.
func (s *Store) RetentionDays(ctx context.Context) (int, error) {
	var raw string
	err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, retentionDaysKey).Scan(&raw)
	if errors.Is(err, sql.ErrNoRows) {
		return DefaultRetentionDays, nil
	}
	if err != nil {
		return 0, fmt.Errorf("read retention_days: %w", err)
	}
	days, err := strconv.Atoi(raw)
	if err != nil {
		return 0, fmt.Errorf("parse retention_days %q: %w", raw, err)
	}
	if days < 0 {
		return 0, fmt.Errorf("stored retention_days must be non-negative, got %d", days)
	}
	return days, nil
}

// SetRetentionDays stores the retention window in days (0 = keep forever).
func (s *Store) SetRetentionDays(ctx context.Context, days int) error {
	if days < 0 || days > MaxRetentionDays {
		return fmt.Errorf("set retention_days: must be between 0 and %d, got %d", MaxRetentionDays, days)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, retentionDaysKey, strconv.Itoa(days)); err != nil {
		return fmt.Errorf("set retention_days: %w", err)
	}
	return nil
}

// SeedRetentionDays stores days only when retention_days is not set yet.
func (s *Store) SeedRetentionDays(ctx context.Context, days int) error {
	if days < 0 {
		return fmt.Errorf("seed retention_days: must be non-negative, got %d", days)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO NOTHING`, retentionDaysKey, strconv.Itoa(days)); err != nil {
		return fmt.Errorf("seed retention_days: %w", err)
	}
	return nil
}

// DeleteEventsBefore deletes events whose occurred_at is strictly before cutoff
// in batches of at most batch rows, each in its own transaction, until none
// remain. It returns the total number deleted.
func (s *Store) DeleteEventsBefore(ctx context.Context, cutoff time.Time, batch int) (deleted int64, err error) {
	if batch <= 0 {
		batch = RetentionDeleteBatch
	}
	ts := cutoff.UTC().Format(timeLayout)
	for {
		if err := ctx.Err(); err != nil {
			return deleted, fmt.Errorf("delete events before %s: %w", ts, err)
		}
		tx, err := s.db.BeginTx(ctx, nil)
		if err != nil {
			return deleted, fmt.Errorf("delete events before %s: %w", ts, err)
		}
		res, err := tx.ExecContext(ctx, `DELETE FROM audit_events WHERE id IN (
			SELECT id FROM audit_events WHERE occurred_at < ? ORDER BY occurred_at LIMIT ?)`, ts, batch)
		if err != nil {
			_ = tx.Rollback()
			return deleted, fmt.Errorf("delete events before %s: %w", ts, err)
		}
		n, err := res.RowsAffected()
		if err != nil {
			_ = tx.Rollback()
			return deleted, fmt.Errorf("delete events before %s: %w", ts, err)
		}
		if err := tx.Commit(); err != nil {
			return deleted, fmt.Errorf("delete events before %s: %w", ts, err)
		}
		deleted += n
		if n < int64(batch) {
			return deleted, nil
		}
	}
}

// SnapshotTo writes a consistent copy of the database to path using VACUUM INTO.
// The destination file must not exist.
func (s *Store) SnapshotTo(path string) error {
	if path == "" {
		return errors.New("snapshot path must not be empty")
	}
	if _, err := s.db.ExecContext(context.Background(), `VACUUM INTO ?`, path); err != nil {
		return fmt.Errorf("snapshot database to %s: %w", path, err)
	}
	return nil
}

// Checkpoint truncates the WAL file after flushing it into the database.
func (s *Store) Checkpoint(ctx context.Context) error {
	if _, err := s.db.ExecContext(ctx, `PRAGMA wal_checkpoint(TRUNCATE)`); err != nil {
		return fmt.Errorf("checkpoint sqlite: %w", err)
	}
	return nil
}
