package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
	"unicode/utf8"
)

const (
	// MaxRetentionDays is the largest accepted hot retention window (10 years).
	MaxRetentionDays = 3650
	// MaxArchiveReasonLen bounds the failure reason stored for an archived day.
	MaxArchiveReasonLen = 500

	// ArchiveStatusVerified: the day file was written and verified, its rows
	// are not removed yet. ArchiveStatusArchived: rows removed.
	// ArchiveStatusFailed: the last attempt failed; the day is retried.
	ArchiveStatusVerified = "verified"
	ArchiveStatusArchived = "archived"
	ArchiveStatusFailed   = "failed"

	archiveEnabledKey = "archive.enabled"
	archiveDestKey    = "archive.destination"
	dayLayout         = "2006-01-02"
)

// ArchiveSettings is the cold archive configuration. Destination is a local
// absolute path or a UNC share.
type ArchiveSettings struct {
	Enabled     bool
	Destination string
}

// LoadArchiveSettings returns the stored archive settings (disabled and empty
// when never saved).
func (s *Store) LoadArchiveSettings(ctx context.Context) (ArchiveSettings, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT key, value FROM settings WHERE key IN (?, ?)`, archiveEnabledKey, archiveDestKey)
	if err != nil {
		return ArchiveSettings{}, fmt.Errorf("read archive settings: %w", err)
	}
	defer rows.Close()
	var out ArchiveSettings
	for rows.Next() {
		var k, v string
		if err := rows.Scan(&k, &v); err != nil {
			return ArchiveSettings{}, fmt.Errorf("scan archive settings: %w", err)
		}
		switch k {
		case archiveEnabledKey:
			out.Enabled = v == "1"
		case archiveDestKey:
			out.Destination = v
		}
	}
	if err := rows.Err(); err != nil {
		return ArchiveSettings{}, fmt.Errorf("iterate archive settings: %w", err)
	}
	return out, nil
}

// SaveArchiveSettings stores both archive settings atomically.
func (s *Store) SaveArchiveSettings(ctx context.Context, cfg ArchiveSettings) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("save archive settings: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	enabled := "0"
	if cfg.Enabled {
		enabled = "1"
	}
	for _, kv := range [][2]string{{archiveEnabledKey, enabled}, {archiveDestKey, cfg.Destination}} {
		if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
			ON CONFLICT (key) DO UPDATE SET value = excluded.value`, kv[0], kv[1]); err != nil {
			return fmt.Errorf("write %s: %w", kv[0], err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("save archive settings: %w", err)
	}
	return nil
}

// ArchivedDay is the bookkeeping row of one UTC day (YYYY-MM-DD).
type ArchivedDay struct {
	Day        string
	Rows       int64
	Bytes      int64
	SHA256     string
	Path       string
	MaxRowID   int64
	VerifiedAt time.Time // zero when the day never verified
	Status     string
	Reason     string
}

// PutArchivedDay inserts or replaces the row of d.Day. The reason is cut to
// MaxArchiveReasonLen bytes.
func (s *Store) PutArchivedDay(ctx context.Context, d ArchivedDay) error {
	verified := ""
	if !d.VerifiedAt.IsZero() {
		verified = d.VerifiedAt.UTC().Format(timeLayout)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO archived_days
		(day, row_count, bytes, sha256, path, max_rowid, verified_at, status, reason)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (day) DO UPDATE SET row_count = excluded.row_count, bytes = excluded.bytes,
			sha256 = excluded.sha256, path = excluded.path, max_rowid = excluded.max_rowid,
			verified_at = excluded.verified_at, status = excluded.status, reason = excluded.reason`,
		d.Day, d.Rows, d.Bytes, d.SHA256, d.Path, d.MaxRowID, verified, d.Status, boundReason(d.Reason)); err != nil {
		return fmt.Errorf("write archived day %s: %w", d.Day, err)
	}
	return nil
}

func boundReason(r string) string {
	if len(r) <= MaxArchiveReasonLen {
		return r
	}
	r = r[:MaxArchiveReasonLen]
	for !utf8.ValidString(r) {
		r = r[:len(r)-1]
	}
	return r
}

const archivedDayColumns = `day, row_count, bytes, sha256, path, max_rowid, verified_at, status, reason`

func scanArchivedDay(sc interface{ Scan(...any) error }) (ArchivedDay, error) {
	var d ArchivedDay
	var verified string
	if err := sc.Scan(&d.Day, &d.Rows, &d.Bytes, &d.SHA256, &d.Path, &d.MaxRowID, &verified, &d.Status, &d.Reason); err != nil {
		return ArchivedDay{}, err
	}
	if verified != "" {
		t, err := time.Parse(timeLayout, verified)
		if err != nil {
			return ArchivedDay{}, fmt.Errorf("parse verified_at: %w", err)
		}
		d.VerifiedAt = t
	}
	return d, nil
}

// GetArchivedDay returns the row of day; ok is false when there is none.
func (s *Store) GetArchivedDay(ctx context.Context, day string) (ArchivedDay, bool, error) {
	d, err := scanArchivedDay(s.db.QueryRowContext(ctx, `SELECT `+archivedDayColumns+` FROM archived_days WHERE day = ?`, day))
	if errors.Is(err, sql.ErrNoRows) {
		return ArchivedDay{}, false, nil
	}
	if err != nil {
		return ArchivedDay{}, false, fmt.Errorf("read archived day %s: %w", day, err)
	}
	return d, true, nil
}

// ListArchivedDays returns the days with the given status, oldest first.
func (s *Store) ListArchivedDays(ctx context.Context, status string) ([]ArchivedDay, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+archivedDayColumns+` FROM archived_days WHERE status = ? ORDER BY day`, status)
	if err != nil {
		return nil, fmt.Errorf("list archived days: %w", err)
	}
	defer rows.Close()
	var out []ArchivedDay
	for rows.Next() {
		d, err := scanArchivedDay(rows)
		if err != nil {
			return nil, fmt.Errorf("scan archived day: %w", err)
		}
		out = append(out, d)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate archived days: %w", err)
	}
	return out, nil
}

// MaxEventRowID returns the highest audit_events rowid (0 when empty).
func (s *Store) MaxEventRowID(ctx context.Context) (int64, error) {
	var n int64
	if err := s.db.QueryRowContext(ctx, `SELECT COALESCE(MAX(rowid), 0) FROM audit_events`).Scan(&n); err != nil {
		return 0, fmt.Errorf("read max event rowid: %w", err)
	}
	return n, nil
}

// NextEventDayBefore returns the oldest UTC day (YYYY-MM-DD) that still has
// events strictly before before and is not already verified or archived. A
// failed day that had been verified (it has rows recorded) is left to the
// resume step: re-exporting it from a partly deleted table would archive less.
func (s *Store) NextEventDayBefore(ctx context.Context, before time.Time) (string, bool, error) {
	var day string
	err := s.db.QueryRowContext(ctx, `SELECT substr(occurred_at, 1, 10) FROM audit_events
		WHERE occurred_at < ?
		  AND substr(occurred_at, 1, 10) NOT IN (SELECT day FROM archived_days WHERE status IN (?, ?) OR (status = ? AND row_count > 0))
		ORDER BY occurred_at LIMIT 1`,
		before.UTC().Format(timeLayout), ArchiveStatusVerified, ArchiveStatusArchived, ArchiveStatusFailed).Scan(&day)
	if errors.Is(err, sql.ErrNoRows) {
		return "", false, nil
	}
	if err != nil {
		return "", false, fmt.Errorf("find next day to archive: %w", err)
	}
	return day, true, nil
}

// dayBounds returns the fixed-width [lo, hi) timestamps of a UTC day.
func dayBounds(day string) (lo, hi string, err error) {
	t, err := time.Parse(dayLayout, day)
	if err != nil {
		return "", "", fmt.Errorf("day %q must be YYYY-MM-DD: %w", day, err)
	}
	return t.Format(timeLayout), t.AddDate(0, 0, 1).Format(timeLayout), nil
}

// StreamEventsInDay calls fn for each event of the UTC day with rowid <=
// maxRowID, oldest first, one row at a time (memory stays bounded). Iteration
// stops at the first error fn returns.
func (s *Store) StreamEventsInDay(ctx context.Context, day string, maxRowID int64, fn func(Event) error) error {
	lo, hi, err := dayBounds(day)
	if err != nil {
		return err
	}
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events
		WHERE occurred_at >= ? AND occurred_at < ? AND rowid <= ? ORDER BY occurred_at, rowid`, lo, hi, maxRowID)
	if err != nil {
		return fmt.Errorf("stream events of %s: %w", day, err)
	}
	defer rows.Close()
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return fmt.Errorf("scan event of %s: %w", day, err)
		}
		if err := fn(e); err != nil {
			return err
		}
	}
	if err := rows.Err(); err != nil {
		return fmt.Errorf("iterate events of %s: %w", day, err)
	}
	return nil
}

// CountEventsInDay counts the events StreamEventsInDay would yield.
func (s *Store) CountEventsInDay(ctx context.Context, day string, maxRowID int64) (int64, error) {
	lo, hi, err := dayBounds(day)
	if err != nil {
		return 0, err
	}
	var n int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events
		WHERE occurred_at >= ? AND occurred_at < ? AND rowid <= ?`, lo, hi, maxRowID).Scan(&n); err != nil {
		return 0, fmt.Errorf("count events of %s: %w", day, err)
	}
	return n, nil
}
