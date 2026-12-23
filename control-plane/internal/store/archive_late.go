package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"
)

// deleteIDsBatch bounds the ids per DELETE statement.
const deleteIDsBatch = 500

// DeleteEventsByID deletes exactly the events with the given ids that belong
// to the UTC day (rows of other days are never touched even if an id matches)
// and returns how many were deleted. Ids are processed in chunks.
func (s *Store) DeleteEventsByID(ctx context.Context, day string, ids []string) (int64, error) {
	lo, hi, err := dayBounds(day)
	if err != nil {
		return 0, err
	}
	var deleted int64
	for start := 0; start < len(ids); start += deleteIDsBatch {
		if err := ctx.Err(); err != nil {
			return deleted, fmt.Errorf("delete events of %s: %w", day, err)
		}
		chunk := ids[start:min(start+deleteIDsBatch, len(ids))]
		args := make([]any, 0, len(chunk)+2)
		args = append(args, lo, hi)
		for _, id := range chunk {
			args = append(args, id)
		}
		res, err := s.db.ExecContext(ctx, `DELETE FROM audit_events WHERE occurred_at >= ? AND occurred_at < ?
			AND id IN (`+strings.TrimSuffix(strings.Repeat("?,", len(chunk)), ",")+`)`, args...)
		if err != nil {
			return deleted, fmt.Errorf("delete events of %s: %w", day, err)
		}
		n, err := res.RowsAffected()
		if err != nil {
			return deleted, fmt.Errorf("delete events of %s: %w", day, err)
		}
		deleted += n
	}
	return deleted, nil
}

// NextLateDay returns the oldest archived day that still has events in SQLite:
// events that arrived after the day was archived.
func (s *Store) NextLateDay(ctx context.Context) (string, bool, error) {
	var day string
	err := s.db.QueryRowContext(ctx, `SELECT d.day FROM archived_days d WHERE d.status = ? AND EXISTS (
		SELECT 1 FROM audit_events e
		WHERE e.occurred_at >= d.day || 'T00:00:00.000000000Z'
		  AND e.occurred_at < date(d.day, '+1 day') || 'T00:00:00.000000000Z')
		ORDER BY d.day LIMIT 1`, ArchiveStatusArchived).Scan(&day)
	if errors.Is(err, sql.ErrNoRows) {
		return "", false, nil
	}
	if err != nil {
		return "", false, fmt.Errorf("find late events: %w", err)
	}
	return day, true, nil
}

// PendingLateRows counts events in SQLite that belong to an already archived
// day and are not archived yet.
func (s *Store) PendingLateRows(ctx context.Context) (int64, error) {
	var n int64
	err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM archived_days d JOIN audit_events e
		ON e.occurred_at >= d.day || 'T00:00:00.000000000Z'
		AND e.occurred_at < date(d.day, '+1 day') || 'T00:00:00.000000000Z'
		WHERE d.status = ?`, ArchiveStatusArchived).Scan(&n)
	if err != nil {
		return 0, fmt.Errorf("count late events: %w", err)
	}
	return n, nil
}

// ArchivedSegment is the bookkeeping row of one late segment of a day.
type ArchivedSegment struct {
	ArchivedDay
	Seq int
}

// PutArchivedSegment inserts or replaces the row of (Day, Seq).
func (s *Store) PutArchivedSegment(ctx context.Context, g ArchivedSegment) error {
	verified := ""
	if !g.VerifiedAt.IsZero() {
		verified = g.VerifiedAt.UTC().Format(timeLayout)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO archived_segments
		(day, seq, row_count, bytes, sha256, path, max_rowid, verified_at, status, reason)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (day, seq) DO UPDATE SET row_count = excluded.row_count, bytes = excluded.bytes,
			sha256 = excluded.sha256, path = excluded.path, max_rowid = excluded.max_rowid,
			verified_at = excluded.verified_at, status = excluded.status, reason = excluded.reason`,
		g.Day, g.Seq, g.Rows, g.Bytes, g.SHA256, g.Path, g.MaxRowID, verified, g.Status, boundReason(g.Reason)); err != nil {
		return fmt.Errorf("write archived segment %s/%d: %w", g.Day, g.Seq, err)
	}
	return nil
}

// ListArchivedSegments returns the segments with the given status, oldest first.
func (s *Store) ListArchivedSegments(ctx context.Context, status string) ([]ArchivedSegment, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+archivedDayColumns+`, seq FROM archived_segments WHERE status = ? ORDER BY day, seq`, status)
	if err != nil {
		return nil, fmt.Errorf("list archived segments: %w", err)
	}
	defer rows.Close()
	var out []ArchivedSegment
	for rows.Next() {
		var g ArchivedSegment
		var verified string
		if err := rows.Scan(&g.Day, &g.Rows, &g.Bytes, &g.SHA256, &g.Path, &g.MaxRowID, &verified, &g.Status, &g.Reason, &g.Seq); err != nil {
			return nil, fmt.Errorf("scan archived segment: %w", err)
		}
		if verified != "" {
			if g.VerifiedAt, err = time.Parse(timeLayout, verified); err != nil {
				return nil, fmt.Errorf("parse verified_at: %w", err)
			}
		}
		out = append(out, g)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate archived segments: %w", err)
	}
	return out, nil
}

// NextSegmentSeq returns the segment number to use for the next late export of
// day: one past the highest recorded, or the same number again when that
// segment failed before anything was exported.
func (s *Store) NextSegmentSeq(ctx context.Context, day string) (int, error) {
	var seq int
	var status string
	var rows int64
	err := s.db.QueryRowContext(ctx, `SELECT seq, status, row_count FROM archived_segments WHERE day = ? ORDER BY seq DESC LIMIT 1`, day).
		Scan(&seq, &status, &rows)
	if errors.Is(err, sql.ErrNoRows) {
		return 1, nil
	}
	if err != nil {
		return 0, fmt.Errorf("read segments of %s: %w", day, err)
	}
	if status == ArchiveStatusFailed && rows == 0 {
		return seq, nil
	}
	return seq + 1, nil
}
