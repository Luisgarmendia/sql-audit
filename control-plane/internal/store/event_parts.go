package store

import (
	"context"
	"fmt"
	"slices"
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

// EventParts returns the statement parts of e: the audit events of one record
// that did not fit in one, or e alone. See statementRuns.
func (s *Store) EventParts(ctx context.Context, e Event) (EventParts, error) {
	run, target, err := s.statementOf(ctx, e)
	if err != nil {
		return EventParts{}, err
	}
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

// statementOf returns the events of the statement e is a part of, in order, and
// where e is among them. A statement longer than what EventParts shows is read
// only around e.
func (s *Store) statementOf(ctx context.Context, e Event) ([]Event, int, error) {
	records, err := s.partRecords(ctx, `WHERE instance_id = ? AND occurred_at = ? AND session_id = ?`,
		[]any{e.InstanceID, e.OccurredAt.UTC().Format(timeLayout), e.SessionID})
	if err != nil {
		return nil, 0, fmt.Errorf("event parts %s: %w", e.ID, err)
	}
	for _, run := range statementRuns(records) {
		at := slices.IndexFunc(run, func(p partRecord) bool { return p.id == e.ID })
		if at < 0 {
			continue
		}
		first := max(0, at-MaxStatementParts)
		run = run[first:min(len(run), at+MaxStatementParts+1)]
		ids := make([]any, len(run))
		for i, p := range run {
			ids[i] = p.id
		}
		events, err := s.eventsByID(ctx, ids)
		if err != nil {
			return nil, 0, fmt.Errorf("event parts %s: %w", e.ID, err)
		}
		out := make([]Event, len(run))
		for i, p := range run {
			out[i] = events[p.id]
		}
		return out, at - first, nil
	}
	return nil, 0, fmt.Errorf("event parts %s: event not stored", e.ID)
}

func (s *Store) eventsByID(ctx context.Context, ids []any) (map[string]Event, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events WHERE id IN (?`+
		strings.Repeat(", ?", len(ids)-1)+`)`, ids...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]Event{}
	for rows.Next() {
		ev, err := scanEvent(rows)
		if err != nil {
			return nil, err
		}
		out[ev.ID] = ev
	}
	return out, rows.Err()
}

// SplitPartIDs returns the ids of the given events that belong to a statement
// written as more than one audit event (see statementRuns). It runs one query
// for the whole page; an event id is present only when its statement is split.
func (s *Store) SplitPartIDs(ctx context.Context, events []Event) (map[string]bool, error) {
	out := map[string]bool{}
	if len(events) == 0 {
		return out, nil
	}
	type key struct{ instance, occurred, session string }
	keyOf := func(e Event) key {
		return key{e.InstanceID, e.OccurredAt.UTC().Format(timeLayout), e.SessionID}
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
	args := make([]any, 0, 3*len(keys))
	for i, k := range keys {
		conds[i] = "(instance_id = ? AND occurred_at = ? AND session_id = ?)"
		args = append(args, k.instance, k.occurred, k.session)
	}
	records, err := s.partRecords(ctx, `WHERE `+strings.Join(conds, " OR "), args)
	if err != nil {
		return nil, err
	}
	split := map[string]bool{}
	for _, run := range statementRuns(records) {
		for _, p := range run {
			split[p.id] = len(run) > 1
		}
	}
	for _, e := range events {
		if split[e.ID] {
			out[e.ID] = true
		}
	}
	return out, nil
}
