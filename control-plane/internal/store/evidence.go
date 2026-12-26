package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sort"
	"time"
)

// ErrEvidenceTooManyEvents reports that an evidence query matched more rows
// than the caller's cap.
var ErrEvidenceTooManyEvents = errors.New("evidence query exceeds row count limit")

// QueryEventsForEvidence returns every event matching f in chronological
// order (occurred_at, then sequence_no) without the list page limit. Hidden
// batch rows are excluded unless f.IncludeBatches is set.
func (s *Store) QueryEventsForEvidence(ctx context.Context, f EventFilter) ([]Event, error) {
	where, args := eventConditions(f, false)
	return s.queryEvidenceEvents(ctx, where, args, 0, "query evidence events", "scan evidence event")
}

// QueryEventsForEvidenceBounded returns the same events as
// QueryEventsForEvidence but fails with ErrEvidenceTooManyEvents before
// loading the rows when the match count exceeds maxRows.
func (s *Store) QueryEventsForEvidenceBounded(ctx context.Context, f EventFilter, maxRows int) ([]Event, error) {
	where, args := eventConditions(f, false)
	return s.queryEvidenceEvents(ctx, where, args, maxRows, "query evidence events", "scan evidence event")
}

func (s *Store) queryEvidenceEvents(ctx context.Context, where string, args []any, maxRows int, op, scanMsg string) ([]Event, error) {
	if maxRows > 0 {
		var n int
		if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events `+where, args...).Scan(&n); err != nil {
			return nil, fmt.Errorf("count %s: %w", op, err)
		}
		if n > maxRows {
			return nil, fmt.Errorf("%s: %w", op, ErrEvidenceTooManyEvents)
		}
	}
	query := `SELECT ` + eventColumns + ` FROM audit_events ` + where +
		` ORDER BY occurred_at ASC, sequence_no ASC, id ASC`
	queryArgs := args
	if maxRows > 0 {
		query += ` LIMIT ?`
		queryArgs = append(append([]any{}, args...), maxRows+1)
	}
	rows, err := s.db.QueryContext(ctx, query, queryArgs...)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", op, err)
	}
	defer rows.Close()
	var out []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", scanMsg, err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate %s: %w", op, err)
	}
	if maxRows > 0 && len(out) > maxRows {
		return nil, fmt.Errorf("%s: %w", op, ErrEvidenceTooManyEvents)
	}
	return out, nil
}

// IncidentEvidenceEvents returns the related events of an incident in
// chronological order, using the same conditions and view as the incident
// detail: hidden batch rows are excluded for ordinary rules, while rows_over
// incidents show their linked access events instead of batch rows.
func (s *Store) IncidentEvidenceEvents(ctx context.Context, sc IncidentScope) ([]Event, error) {
	return s.incidentEvidenceEvents(ctx, sc, 0)
}

// IncidentEvidenceEventsBounded returns the same events as
// IncidentEvidenceEvents but fails with ErrEvidenceTooManyEvents before
// loading the rows when the match count exceeds maxRows.
func (s *Store) IncidentEvidenceEventsBounded(ctx context.Context, sc IncidentScope, maxRows int) ([]Event, error) {
	return s.incidentEvidenceEvents(ctx, sc, maxRows)
}

func (s *Store) incidentEvidenceEvents(ctx context.Context, sc IncidentScope, maxRows int) ([]Event, error) {
	where, args, err := s.incidentConditions(ctx, sc)
	if err != nil {
		return nil, fmt.Errorf("incident evidence events: %w", err)
	}
	if sc.Rule.RowsOver != nil {
		if maxRows > 0 {
			var n int
			if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events `+where, args...).Scan(&n); err != nil {
				return nil, fmt.Errorf("count incident evidence events: %w", err)
			}
			if n > maxRows {
				return nil, fmt.Errorf("incident evidence events: %w", ErrEvidenceTooManyEvents)
			}
		}
		matches, err := s.eventsForWhere(ctx, where, args)
		if err != nil {
			return nil, fmt.Errorf("incident evidence events: %w", err)
		}
		view, err := s.relatedViewFromMatches(ctx, matches)
		if err != nil {
			return nil, fmt.Errorf("incident evidence events: %w", err)
		}
		if maxRows > 0 && len(view) > maxRows {
			return nil, fmt.Errorf("incident evidence events: %w", ErrEvidenceTooManyEvents)
		}
		sort.SliceStable(view, func(i, j int) bool {
			if !view[i].OccurredAt.Equal(view[j].OccurredAt) {
				return view[i].OccurredAt.Before(view[j].OccurredAt)
			}
			if view[i].SequenceNo != view[j].SequenceNo {
				return view[i].SequenceNo < view[j].SequenceNo
			}
			return view[i].ID < view[j].ID
		})
		return view, nil
	}
	return s.queryEvidenceEvents(ctx, where, args, maxRows, "incident evidence events", "scan incident evidence event")
}

// EarliestEventAt returns the occurred_at of the oldest visible event, scoped
// to instanceID when non-empty. ok is false when there is no such event.
func (s *Store) EarliestEventAt(ctx context.Context, instanceID string) (t time.Time, ok bool, err error) {
	query := `SELECT MIN(occurred_at) FROM audit_events WHERE ` + hiddenActionsCond
	var args []any
	if instanceID != "" {
		query += ` AND instance_id = ?`
		args = append(args, instanceID)
	}
	var earliest sql.NullString
	if err := s.db.QueryRowContext(ctx, query, args...).Scan(&earliest); err != nil {
		return time.Time{}, false, fmt.Errorf("earliest evidence event: %w", err)
	}
	if !earliest.Valid || earliest.String == "" {
		return time.Time{}, false, nil
	}
	t, err = parseEventTime(earliest.String)
	if err != nil {
		return time.Time{}, false, err
	}
	return t, true, nil
}
