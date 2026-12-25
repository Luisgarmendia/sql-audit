package store

import (
	"context"
	"fmt"
	"time"
)

const (
	// DefaultTimelineLimit is the page size used when a timeline query
	// specifies no limit.
	DefaultTimelineLimit = 200
	// MaxTimelineLimit caps the number of events a timeline page may return.
	MaxTimelineLimit = 1000
)

// Timeline returns events matching f in chronological order (occurred_at ASC,
// sequence_no ASC), plus the total number of matches in the range ignoring
// limit and offset.
func (s *Store) Timeline(ctx context.Context, f EventFilter, limit, offset int) ([]Event, int, error) {
	if offset < 0 {
		return nil, 0, fmt.Errorf("timeline: offset must be non-negative, got %d", offset)
	}
	if limit <= 0 {
		limit = DefaultTimelineLimit
	}
	if limit > MaxTimelineLimit {
		limit = MaxTimelineLimit
	}
	f.ftsMatch = s.searchMatch(ctx, f.Query)
	f.ftsStatementMatch = s.searchMatchCols(ctx, f.StatementQuery, ftsStatementColumns)
	where, args := eventConditions(f, false)
	var total int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events `+where, args...).Scan(&total); err != nil {
		return nil, 0, fmt.Errorf("count timeline events: %w", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events `+where+
		` ORDER BY occurred_at ASC, sequence_no ASC, id ASC LIMIT ? OFFSET ?`,
		append(append([]any{}, args...), limit, offset)...)
	if err != nil {
		return nil, 0, fmt.Errorf("query timeline events: %w", err)
	}
	defer rows.Close()
	var out []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, 0, fmt.Errorf("scan timeline event: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate timeline events: %w", err)
	}
	return out, int(total), nil
}

// TimelineRange resolves a range identifier to [from, to) relative to now.
// "all" has no bounds. An unknown range returns ErrInvalidDashboardRange.
func TimelineRange(rng string, now time.Time) (time.Time, time.Time, error) {
	if rng == "" || rng == DashboardRangeAll {
		if rng == DashboardRangeAll {
			return time.Time{}, time.Time{}, nil
		}
		rng = DashboardRange24h
	}
	spec, ok := dashboardRanges[rng]
	if !ok {
		return time.Time{}, time.Time{}, fmt.Errorf("%w: %q", ErrInvalidDashboardRange, rng)
	}
	to := now.UTC()
	return to.Add(-spec.span), to, nil
}
