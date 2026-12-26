package store

import (
	"cmp"
	"context"
	"fmt"
	"slices"
	"unicode/utf16"
)

// statementRecordChars is what one audit record holds of a statement (SQL
// Server's statement column is nvarchar(4000)): a longer one goes on in the
// next record. A shorter record is therefore never followed by another part.
const statementRecordChars = 4000

// partRecord is what decides whether audit events are parts of one statement.
type partRecord struct {
	id, instance, occurred, session     string
	seq                                 int64
	action, object, principal, database string
	// full marks a statement that filled its record.
	full bool
	// group and number are sequence_group_id and sequence_number of the audit
	// record, "" and 0 for events that do not carry them.
	group  string
	number int64
}

// partColumns reads a partRecord. The statement is taken from raw, which keeps
// what an older agent cut off the statement column, and is only returned when
// it has bytes enough to fill a record (never fewer bytes than units).
var partColumns = fmt.Sprintf(`id, instance_id, occurred_at, session_id, sequence_no, action,
	COALESCE(object_name, ''), principal, COALESCE(database_name, ''),
	CASE WHEN length(CAST(COALESCE(CASE WHEN json_valid(raw) THEN json_extract(raw, '$.statement') END, statement, '') AS BLOB)) >= %d
		THEN COALESCE(CASE WHEN json_valid(raw) THEN json_extract(raw, '$.statement') END, statement, '') ELSE '' END,
	COALESCE(CASE WHEN json_valid(raw) THEN json_extract(raw, '$.sequence_group_id') END, ''),
	COALESCE(CASE WHEN json_valid(raw) THEN json_extract(raw, '$.sequence_number') END, 0)`, statementRecordChars)

// utf16Units is the length of s as SQL Server counts it.
func utf16Units(s string) int {
	n := 0
	for _, r := range s {
		n += utf16.RuneLen(r)
	}
	return n
}

// fullStatementRecord mirrors the statement length check of partColumns: a
// record whose statement text reaches the record size can be followed by
// another part of the same statement.
func fullStatementRecord(e Event, raw eventRaw) bool {
	text := ""
	if raw.Statement != nil {
		text = *raw.Statement
	} else if e.Statement != nil {
		text = *e.Statement
	}
	return utf16Units(text) >= statementRecordChars
}

func (s *Store) partRecords(ctx context.Context, where string, args []any) ([]partRecord, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+partColumns+` FROM audit_events `+where, args...)
	if err != nil {
		return nil, fmt.Errorf("read statement parts: %w", err)
	}
	defer rows.Close()
	var out []partRecord
	for rows.Next() {
		var p partRecord
		var statement string
		if err := rows.Scan(&p.id, &p.instance, &p.occurred, &p.session, &p.seq, &p.action, &p.object,
			&p.principal, &p.database, &statement, &p.group, &p.number); err != nil {
			return nil, fmt.Errorf("scan statement part: %w", err)
		}
		p.full = utf16Units(statement) >= statementRecordChars
		out = append(out, p)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate statement parts: %w", err)
	}
	return out, nil
}

// continues reports whether next is the part that follows prev. With sequence
// group ids, parts share one and their numbers go up. Without them, only what a
// split would look like counts: a full record followed at once by one of the
// same action, object, principal and database. In doubt they are not joined.
func continues(prev, next partRecord) bool {
	if prev.instance != next.instance || prev.occurred != next.occurred || prev.session != next.session {
		return false
	}
	if prev.group != "" || next.group != "" {
		return prev.group == next.group && prev.number < next.number
	}
	return prev.full && next.seq == prev.seq+1 && prev.action == next.action && prev.object == next.object &&
		prev.principal == next.principal && prev.database == next.database
}

// statementRuns splits records into statements, the parts of each in order. It
// is the one rule for joining, marking and counting.
func statementRuns(records []partRecord) [][]partRecord {
	slices.SortFunc(records, func(a, b partRecord) int {
		return cmp.Or(cmp.Compare(a.instance, b.instance), cmp.Compare(a.occurred, b.occurred),
			cmp.Compare(a.session, b.session), cmp.Compare(a.group, b.group), cmp.Compare(a.number, b.number),
			cmp.Compare(a.seq, b.seq), cmp.Compare(a.id, b.id))
	})
	var runs [][]partRecord
	for i, p := range records {
		if i > 0 && continues(records[i-1], p) {
			runs[len(runs)-1] = append(runs[len(runs)-1], p)
			continue
		}
		runs = append(runs, []partRecord{p})
	}
	return runs
}
