package store

import (
	"context"
	"database/sql"
	"fmt"
	"sort"
	"time"
)

// QueryEventsForEvidence returns every event matching f in chronological
// order (occurred_at, then sequence_no) without the list page limit. Hidden
// batch rows are excluded unless f.IncludeBatches is set.
func (s *Store) QueryEventsForEvidence(ctx context.Context, f EventFilter) ([]Event, error) {
	where, args := eventConditions(f, false)
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events `+where+
		` ORDER BY occurred_at ASC, sequence_no ASC, id ASC`, args...)
	if err != nil {
		return nil, fmt.Errorf("query evidence events: %w", err)
	}
	defer rows.Close()
	var out []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, fmt.Errorf("scan evidence event: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate evidence events: %w", err)
	}
	return out, nil
}

// IncidentEvidenceEvents returns the related events of an incident in
// chronological order, using the same conditions and view as the incident
// detail: hidden batch rows are excluded for ordinary rules, while rows_over
// incidents show their linked access events instead of batch rows.
func (s *Store) IncidentEvidenceEvents(ctx context.Context, sc IncidentScope) ([]Event, error) {
	where, args, err := s.incidentConditions(ctx, sc)
	if err != nil {
		return nil, fmt.Errorf("incident evidence events: %w", err)
	}
	if sc.Rule.RowsOver != nil {
		matches, err := s.eventsForWhere(ctx, where, args)
		if err != nil {
			return nil, fmt.Errorf("incident evidence events: %w", err)
		}
		view, err := s.relatedViewFromMatches(ctx, matches)
		if err != nil {
			return nil, fmt.Errorf("incident evidence events: %w", err)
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
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events `+where+
		` ORDER BY occurred_at ASC, sequence_no ASC, id ASC`, args...)
	if err != nil {
		return nil, fmt.Errorf("incident evidence events: %w", err)
	}
	defer rows.Close()
	var out []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, fmt.Errorf("scan incident evidence event: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate incident evidence events: %w", err)
	}
	return out, nil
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
