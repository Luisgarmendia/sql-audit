package store

import (
	"context"
	"fmt"
	"sort"
	"strings"
)

const (
	// MaxStatementParts bounds how many audit events one joined statement view
	// returns.
	MaxStatementParts = 64
	// MaxJoinedStatementBytes bounds the joined statement text in UTF-8 bytes.
	MaxJoinedStatementBytes = 256 * 1024
)

// EventPart is one audit event of a (possibly split) statement.
type EventPart struct {
	ID         string
	SequenceNo uint64
	Statement  *string
	IsThis     bool
}

// EventParts is the statement reconstructed from the audit parts that include
// one event: the parts in sequence order and their statements joined by a
// newline, bounded to MaxStatementParts and MaxJoinedStatementBytes.
type EventParts struct {
	Parts           []EventPart
	JoinedStatement string
}

// EventParts returns the statement parts of e. SQL Server writes one long
// statement as several audit events sharing occurred_at and session_id, with
// contiguous sequence numbers (no other event of that session between them).
func (s *Store) EventParts(ctx context.Context, e Event) (EventParts, error) {
	around, err := s.sessionEventsAround(ctx, e)
	if err != nil {
		return EventParts{}, err
	}
	idx := -1
	for i := range around {
		if around[i].ID == e.ID {
			idx = i
			break
		}
	}
	if idx < 0 {
		return EventParts{}, fmt.Errorf("event parts %s: event missing from its session window", e.ID)
	}
	occurred := e.OccurredAt.UTC().Format(timeLayout)
	sameRun := func(a, b Event) bool {
		return a.OccurredAt.UTC().Format(timeLayout) == occurred && b.OccurredAt.UTC().Format(timeLayout) == occurred
	}
	lo, hi := idx, idx
	for lo > 0 && sameRun(around[lo-1], around[lo]) {
		lo--
	}
	for hi+1 < len(around) && sameRun(around[hi], around[hi+1]) {
		hi++
	}

	run := around[lo : hi+1]
	target := idx - lo
	if len(run) > MaxStatementParts {
		start := target - MaxStatementParts/2
		if start < 0 {
			start = 0
		}
		if start+MaxStatementParts > len(run) {
			start = len(run) - MaxStatementParts
		}
		run = run[start : start+MaxStatementParts]
		target -= start
	}
	// Trim the parts farthest from the target until the joined text fits.
	for len(run) > 1 && joinedPartsLen(run) > MaxJoinedStatementBytes {
		switch {
		case target == 0:
			run = run[:len(run)-1]
		case target == len(run)-1:
			run = run[1:]
			target--
		case target >= len(run)-1-target:
			run = run[1:]
			target--
		default:
			run = run[:len(run)-1]
		}
	}

	out := EventParts{Parts: make([]EventPart, len(run))}
	var joined strings.Builder
	for i, part := range run {
		out.Parts[i] = EventPart{ID: part.ID, SequenceNo: part.SequenceNo, Statement: part.Statement, IsThis: part.ID == e.ID}
		if i > 0 {
			joined.WriteByte('\n')
		}
		if part.Statement != nil {
			joined.WriteString(*part.Statement)
		}
	}
	out.JoinedStatement = joined.String()
	return out, nil
}

// joinedPartsLen is the byte length of the joined statements, newlines included.
func joinedPartsLen(events []Event) int {
	n := len(events) - 1
	for _, e := range events {
		if e.Statement != nil {
			n += len(*e.Statement)
		}
	}
	return n
}

// sessionEventsAround loads the events of e's session just before and after
// it, ordered by sequence number then id. Two bounded queries keep a long
// session from loading whole.
func (s *Store) sessionEventsAround(ctx context.Context, e Event) ([]Event, error) {
	const limit = MaxStatementParts + 1
	seq := int64(e.SequenceNo)
	queries := []struct {
		where string
		order string
		arg   int64
	}{
		{"sequence_no <= ?", "DESC", seq},
		{"sequence_no >= ?", "ASC", seq},
	}
	byID := map[string]Event{}
	for _, q := range queries {
		rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events
			WHERE session_id = ? AND `+q.where+`
			ORDER BY sequence_no `+q.order+`, id `+q.order+` LIMIT ?`, e.SessionID, q.arg, limit)
		if err != nil {
			return nil, fmt.Errorf("load session events of %s: %w", e.ID, err)
		}
		for rows.Next() {
			ev, err := scanEvent(rows)
			if err != nil {
				rows.Close()
				return nil, fmt.Errorf("scan session event of %s: %w", e.ID, err)
			}
			byID[ev.ID] = ev
		}
		if err := rows.Err(); err != nil {
			rows.Close()
			return nil, fmt.Errorf("iterate session events of %s: %w", e.ID, err)
		}
		rows.Close()
	}
	out := make([]Event, 0, len(byID))
	for _, ev := range byID {
		out = append(out, ev)
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].SequenceNo != out[j].SequenceNo {
			return out[i].SequenceNo < out[j].SequenceNo
		}
		return out[i].ID < out[j].ID
	})
	return out, nil
}

// SplitPartIDs returns the ids of the given events that belong to a statement
// written as more than one audit event (same occurred_at and session_id). It
// runs one grouped query for the whole page; an event id is present only when
// its statement is split.
func (s *Store) SplitPartIDs(ctx context.Context, events []Event) (map[string]bool, error) {
	out := map[string]bool{}
	if len(events) == 0 {
		return out, nil
	}
	type key struct{ occurred, session string }
	keyOf := func(e Event) key {
		return key{e.OccurredAt.UTC().Format(timeLayout), e.SessionID}
	}
	seen := map[key]bool{}
	keys := make([]key, 0, len(events))
	for _, e := range events {
		k := keyOf(e)
		if !seen[k] {
			seen[k] = true
			keys = append(keys, k)
		}
	}
	conds := make([]string, len(keys))
	args := make([]any, 0, 2*len(keys))
	for i, k := range keys {
		conds[i] = "(occurred_at = ? AND session_id = ?)"
		args = append(args, k.occurred, k.session)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT occurred_at, session_id FROM audit_events WHERE `+
		strings.Join(conds, " OR ")+` GROUP BY occurred_at, session_id HAVING COUNT(*) > 1`, args...)
	if err != nil {
		return nil, fmt.Errorf("group split statement parts: %w", err)
	}
	defer rows.Close()
	split := map[key]bool{}
	for rows.Next() {
		var k key
		if err := rows.Scan(&k.occurred, &k.session); err != nil {
			return nil, fmt.Errorf("scan split statement part: %w", err)
		}
		split[k] = true
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate split statement parts: %w", err)
	}
	for _, e := range events {
		if split[keyOf(e)] {
			out[e.ID] = true
		}
	}
	return out, nil
}
