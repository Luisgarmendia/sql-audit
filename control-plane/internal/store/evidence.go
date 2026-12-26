package store

import (
	"context"
	"database/sql"
	"encoding/json"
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
		if err := s.checkRowsOverEvidenceRows(ctx, matches, maxRows); err != nil {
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

// checkRowsOverEvidenceRows counts the rows a rows_over incident evidence view
// may contain before loading linked access events: the unique non-batch
// matches plus the candidate linked access rows of every target pair. It fails
// with ErrEvidenceTooManyEvents when the count exceeds maxRows.
func (s *Store) checkRowsOverEvidenceRows(ctx context.Context, matches []Event, maxRows int) error {
	if maxRows <= 0 {
		return nil
	}
	seen := map[string]bool{}
	var otherIDs []string
	var batchEvents []Event
	for _, e := range matches {
		if isBatchAction(e.Action) {
			batchEvents = append(batchEvents, e)
			continue
		}
		if !seen[e.ID] {
			seen[e.ID] = true
			otherIDs = append(otherIDs, e.ID)
		}
	}
	if len(otherIDs) > maxRows {
		return ErrEvidenceTooManyEvents
	}
	if len(batchEvents) == 0 {
		return nil
	}
	type pair struct {
		instance, database string
		minLower, maxUpper time.Time
		conns              map[string]bool
	}
	pairs := map[string]*pair{}
	for _, b := range groupLogicalBatches(batchEvents) {
		if b.rep.DatabaseName == nil || b.raw.ConnectionID == "" {
			continue
		}
		k := rowCountsKey(b.rep.InstanceID, *b.rep.DatabaseName)
		p := pairs[k]
		lower := b.windowStart()
		if p == nil {
			p = &pair{instance: b.rep.InstanceID, database: *b.rep.DatabaseName,
				minLower: lower, maxUpper: b.occurred, conns: map[string]bool{}}
			pairs[k] = p
		} else {
			if lower.Before(p.minLower) {
				p.minLower = lower
			}
			if b.occurred.After(p.maxUpper) {
				p.maxUpper = b.occurred
			}
		}
		p.conns[b.raw.ConnectionID] = true
	}
	if len(pairs) == 0 {
		return nil
	}
	var otherJSON string
	if len(otherIDs) > 0 {
		b, err := json.Marshal(otherIDs)
		if err != nil {
			return fmt.Errorf("encode non-batch evidence ids: %w", err)
		}
		otherJSON = string(b)
	}
	keys := make([]string, 0, len(pairs))
	for k := range pairs {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	total := len(otherIDs)
	for _, k := range keys {
		p := pairs[k]
		conns := make([]string, 0, len(p.conns))
		for c := range p.conns {
			conns = append(conns, c)
		}
		sort.Strings(conns)
		args := []any{p.instance, p.database, p.minLower.UTC().Format(timeLayout), p.maxUpper.UTC().Format(timeLayout)}
		placeholders := ""
		for i, c := range conns {
			if i > 0 {
				placeholders += ", "
			}
			placeholders += "?"
			args = append(args, c)
		}
		outer := ` WHERE CASE WHEN json_valid(raw) THEN CASE WHEN json_type(raw, '$.connection_id') = 'text'` +
			` THEN json_extract(raw, '$.connection_id') END END IN (` + placeholders + `)`
		if otherJSON != "" {
			outer += ` AND id NOT IN (SELECT value FROM json_each(?))`
			args = append(args, otherJSON)
		}
		query := `SELECT COUNT(*) FROM (
			SELECT id, raw FROM audit_events
			WHERE instance_id = ? AND database_name = ? AND category = 'dml'
				AND action NOT IN ` + batchActionsIn + `
				AND occurred_at >= ? AND occurred_at <= ?
			ORDER BY occurred_at ASC, sequence_no ASC
			LIMIT 5000
		)` + outer
		var n int
		if err := s.db.QueryRowContext(ctx, query, args...).Scan(&n); err != nil {
			return fmt.Errorf("count rows_over evidence access: %w", err)
		}
		total += n
		if total > maxRows {
			return ErrEvidenceTooManyEvents
		}
	}
	return nil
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
