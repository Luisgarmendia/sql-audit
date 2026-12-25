package store

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"unicode/utf16"
	"unicode/utf8"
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
// one event: the parts in sequence order and their statements joined as SQL
// Server split them, bounded to MaxStatementParts and MaxJoinedStatementBytes.
type EventParts struct {
	Parts           []EventPart
	JoinedStatement string
	// Incomplete says JoinedStatement is not known to be the whole statement:
	// MissingParts are the sequence numbers absent before or between the parts,
	// and MissingEnd that the last part filled its record, so more may follow
	// (a statement ending exactly there looks the same).
	Incomplete   bool
	MissingParts []PartRange
	MissingEnd   bool
}

// PartRange is a range of audit sequence numbers, both ends included.
type PartRange struct{ From, To int64 }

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
	texts := make([]partText, len(run))
	for i, part := range run {
		texts[i] = textOf(part)
		// The note that stands for an unread statement is not part of it.
		if len(run) > 1 && texts[i].unread {
			texts[i] = partText{unread: true}
		}
	}
	// Trim the parts farthest from the target until the joined text fits.
	for len(run) > 1 && joinedPartsLen(texts) > MaxJoinedStatementBytes {
		switch {
		case target == 0:
			run, texts = run[:len(run)-1], texts[:len(texts)-1]
		case target >= len(run)-1-target:
			run, texts = run[1:], texts[1:]
			target--
		default:
			run, texts = run[:len(run)-1], texts[:len(texts)-1]
		}
	}

	out := EventParts{Parts: make([]EventPart, len(run))}
	for i, part := range run {
		out.Parts[i] = EventPart{ID: part.ID, SequenceNo: part.SequenceNo, Statement: texts[i].statement, IsThis: part.ID == e.ID}
	}
	out.JoinedStatement = joinStatements(texts)
	out.MissingParts, out.MissingEnd = missingParts(run, texts)
	out.Incomplete = len(out.MissingParts) > 0 || out.MissingEnd
	return out, nil
}

// partText is the statement of one audit event and the halves of a surrogate
// pair SQL Server cut at its ends (0 when there is none).
type partText struct {
	statement  *string
	head, tail rune
	// number is the audit sequence_number, 0 when the event has none; unread
	// that the agent could not read the statement.
	number int64
	unread bool
}

// missingParts says what the parts, in order, do not hold of their statement.
func missingParts(run []Event, texts []partText) (missing []PartRange, end bool) {
	var previous int64
	add := func(from, to int64) {
		if n := len(missing); n > 0 && missing[n-1].To+1 == from {
			missing[n-1].To = to
			return
		}
		missing = append(missing, PartRange{from, to})
	}
	for i := range run {
		n := texts[i].number
		if n <= 0 {
			continue
		}
		if n > previous+1 {
			add(previous+1, n-1)
		}
		if texts[i].unread && len(run) > 1 {
			add(n, n)
		}
		previous = n
	}
	last := texts[len(texts)-1].statement
	return missing, last != nil && utf16Units(*last) >= statementRecordChars
}

// textOf reads the statement from raw, which holds it whole also for events
// whose statement column was cut; other events use the column.
func textOf(e Event) partText {
	var raw struct {
		Statement  *string  `json:"statement"`
		Head       string   `json:"statement_head_surrogate"`
		Tail       string   `json:"statement_tail_surrogate"`
		Number     int64    `json:"sequence_number"`
		Unreadable []string `json:"unreadable"`
	}
	if json.Unmarshal([]byte(e.Raw), &raw) != nil {
		return partText{statement: e.Statement}
	}
	if raw.Statement == nil || *raw.Statement == "" {
		unread := slices.Contains(raw.Unreadable, "statement") || slices.Contains(raw.Unreadable, "record")
		return partText{statement: e.Statement, number: raw.Number, unread: unread}
	}
	half := func(hex string) rune {
		u, err := strconv.ParseUint(hex, 16, 16)
		if err != nil {
			return 0
		}
		return rune(u)
	}
	return partText{statement: raw.Statement, head: half(raw.Head), tail: half(raw.Tail), number: raw.Number}
}

// joinStatements concatenates the parts with nothing between them. Where a pair
// was cut, the replacement characters standing for its halves become the
// original character again.
func joinStatements(parts []partText) string {
	const replacement = string(utf8.RuneError)
	var joined []byte
	var tail rune
	for _, p := range parts {
		text := ""
		if p.statement != nil {
			text = *p.statement
		}
		if tail != 0 && p.head != 0 && bytes.HasSuffix(joined, []byte(replacement)) && strings.HasPrefix(text, replacement) {
			if r := utf16.DecodeRune(tail, p.head); r != utf8.RuneError {
				joined = utf8.AppendRune(joined[:len(joined)-len(replacement)], r)
				text = text[len(replacement):]
			}
		}
		joined = append(joined, text...)
		tail = p.tail
	}
	return string(joined)
}

// joinedPartsLen is the byte length of the statements together.
func joinedPartsLen(parts []partText) int {
	n := 0
	for _, p := range parts {
		if p.statement != nil {
			n += len(*p.statement)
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
	runs := statementRuns(records)
	if i := slices.IndexFunc(records, func(p partRecord) bool { return p.id == e.ID }); i >= 0 && records[i].group != "" {
		runs = [][]partRecord{groupParts(records, records[i])}
	}
	for _, run := range runs {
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

// groupParts returns the records of target's sequence group, one per number:
// an audit read again stores the same numbers twice. target stands for its own.
// records are already ordered by number (see statementRuns).
func groupParts(records []partRecord, target partRecord) []partRecord {
	var out []partRecord
	for _, p := range records {
		if p.group != target.group {
			continue
		}
		if n := len(out); n > 0 && out[n-1].number == p.number {
			if p.id == target.id {
				out[n-1] = p
			}
			continue
		}
		out = append(out, p)
	}
	return out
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
// written as more than one audit event (see statementRuns). It runs a bounded
// number of grouped queries for the whole page (chunking the OR conditions so
// SQLite's expression depth limit is never hit); an event id is present only
// when its statement is split.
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
	const keyChunk = 250
	var records []partRecord
	for start := 0; start < len(keys); start += keyChunk {
		end := min(start+keyChunk, len(keys))
		conds := make([]string, 0, end-start)
		args := make([]any, 0, 3*(end-start))
		for _, k := range keys[start:end] {
			conds = append(conds, "(instance_id = ? AND occurred_at = ? AND session_id = ?)")
			args = append(args, k.instance, k.occurred, k.session)
		}
		batch, err := s.partRecords(ctx, `WHERE `+strings.Join(conds, " OR "), args)
		if err != nil {
			return nil, err
		}
		records = append(records, batch...)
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
