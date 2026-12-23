package store

import (
	"context"
	"fmt"
	"time"
)

// archiveUnitSelect lists the bookkeeping columns of a day (seq 0) or late
// segment, in the order scanArchiveUnit reads them.
const archiveUnitSelect = `SELECT day, row_count, bytes, sha256, path, max_rowid, verified_at, status, reason, 0 AS seq FROM archived_days
	UNION ALL
	SELECT day, row_count, bytes, sha256, path, max_rowid, verified_at, status, reason, seq FROM archived_segments`

func scanArchiveUnit(sc interface{ Scan(...any) error }) (ArchivedSegment, error) {
	var g ArchivedSegment
	var verified string
	if err := sc.Scan(&g.Day, &g.Rows, &g.Bytes, &g.SHA256, &g.Path, &g.MaxRowID, &verified, &g.Status, &g.Reason, &g.Seq); err != nil {
		return ArchivedSegment{}, err
	}
	if verified != "" {
		t, err := time.Parse(timeLayout, verified)
		if err != nil {
			return ArchivedSegment{}, fmt.Errorf("parse verified_at: %w", err)
		}
		g.VerifiedAt = t
	}
	return g, nil
}

// PutArchivedUnit stores a day (Seq 0) or late segment (Seq > 0) record.
func (s *Store) PutArchivedUnit(ctx context.Context, u ArchivedSegment) error {
	if u.Seq == 0 {
		return s.PutArchivedDay(ctx, u.ArchivedDay)
	}
	return s.PutArchivedSegment(ctx, u)
}

// ListArchiveUnits returns archived days and late segments newest first (by
// day, then segment number, so a late segment precedes its day file), one page
// of them, and the total number of units.
func (s *Store) ListArchiveUnits(ctx context.Context, limit, offset int) ([]ArchivedSegment, int, error) {
	var total int
	if err := s.db.QueryRowContext(ctx, `SELECT (SELECT COUNT(*) FROM archived_days) + (SELECT COUNT(*) FROM archived_segments)`).Scan(&total); err != nil {
		return nil, 0, fmt.Errorf("count archive units: %w", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT * FROM (`+archiveUnitSelect+`) ORDER BY day DESC, seq DESC LIMIT ? OFFSET ?`, limit, offset)
	if err != nil {
		return nil, 0, fmt.Errorf("list archive units: %w", err)
	}
	out, err := collectArchiveUnits(rows)
	return out, total, err
}

// ArchiveUnitsInRange returns the days and late segments whose day lies in
// [fromDay, toDay] (YYYY-MM-DD, inclusive), oldest first, the day file before
// its late segments.
func (s *Store) ArchiveUnitsInRange(ctx context.Context, fromDay, toDay string) ([]ArchivedSegment, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT * FROM (`+archiveUnitSelect+`) WHERE day >= ? AND day <= ? ORDER BY day, seq`, fromDay, toDay)
	if err != nil {
		return nil, fmt.Errorf("list archive units of %s..%s: %w", fromDay, toDay, err)
	}
	return collectArchiveUnits(rows)
}

type archiveRows interface {
	Next() bool
	Scan(...any) error
	Err() error
	Close() error
}

func collectArchiveUnits(rows archiveRows) ([]ArchivedSegment, error) {
	defer rows.Close()
	var out []ArchivedSegment
	for rows.Next() {
		u, err := scanArchiveUnit(rows)
		if err != nil {
			return nil, fmt.Errorf("scan archive unit: %w", err)
		}
		out = append(out, u)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate archive units: %w", err)
	}
	return out, nil
}

// OpenConsult opens a throwaway database at path to hold archived events for a
// read-only consultation. It has the regular schema but no search index:
// `q` uses the LIKE search. The caller deletes the file after Close.
func OpenConsult(path string) (*Store, error) {
	s, err := Open(path)
	if err != nil {
		return nil, err
	}
	for _, name := range ftsTriggerNames {
		if _, err := s.db.ExecContext(context.Background(), `DROP TRIGGER IF EXISTS `+name); err != nil {
			_ = s.Close()
			return nil, fmt.Errorf("open consult database: %w", err)
		}
	}
	s.ftsAvailable = false
	return s, nil
}
