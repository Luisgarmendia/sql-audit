package store

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"testing"
	"time"
	"unicode/utf16"
)

// agentPart is what the agent reports for one record holding units of a
// statement: the text with U+FFFD for half a surrogate pair, and that half.
func agentPart(units []uint16) (text string, raw map[string]any) {
	text = string(utf16.Decode(units))
	raw = map[string]any{"statement": text}
	if len(units) == 0 {
		return text, raw
	}
	if u := units[0]; u >= 0xDC00 && u <= 0xDFFF {
		raw["statement_head_surrogate"] = fmt.Sprintf("%04x", u)
	}
	if u := units[len(units)-1]; u >= 0xD800 && u <= 0xDBFF {
		raw["statement_tail_surrogate"] = fmt.Sprintf("%04x", u)
	}
	return text, raw
}

// insertRecords stores statement as SQL Server splits it, every 4,000 UTF-16
// units, the way an agent that kept only 4096 bytes in the column did.
func insertRecords(t *testing.T, s *Store, session, statement string, grouped bool) []Event {
	t.Helper()
	at := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	units := utf16.Encode([]rune(statement))
	// Sequence numbers are unique per instance.
	seqBase := uint64(0)
	if session != "s1" {
		seqBase = 1000
	}
	var out []Event
	for n := 1; len(units) > 0; n++ {
		size := min(4000, len(units))
		text, raw := agentPart(units[:size])
		units = units[size:]
		if grouped {
			raw["sequence_group_id"], raw["sequence_number"] = "0a", n
		}
		encoded, err := json.Marshal(raw)
		if err != nil {
			t.Fatal(err)
		}
		column := text
		if len(column) > 4096 {
			column = strings.ToValidUTF8(column[:4096], "") + " [truncated]"
		}
		e := Event{ID: fmt.Sprintf("%s-%d", session, n), OccurredAt: at, ReceivedAt: at, InstanceID: "i1",
			Engine: "sql_server", Category: "dml", Action: "SELECT", Principal: "p", Success: true,
			Severity: "info", SessionID: session, SequenceNo: seqBase + uint64(n), Raw: string(encoded), Statement: &column}
		if err := s.Insert(context.Background(), e); err != nil {
			t.Fatal(err)
		}
		out = append(out, e)
	}
	return out
}

// statementOfUnits is exactly n UTF-16 units of accented text and line breaks.
func statementOfUnits(n int) []uint16 {
	return utf16.Encode([]rune(strings.Repeat("á b\r\n c漢  \n", n)))[:n]
}

func TestLongStatementsJoinToTheExactOriginal(t *testing.T) {
	ctx := context.Background()
	build := func(total int, place map[int]string) string {
		units := statementOfUnits(total)
		for at, s := range place {
			copy(units[at:], utf16.Encode([]rune(s)))
		}
		return string(utf16.Decode(units))
	}
	for name, statement := range map[string]string{
		// Units 3999 and 4000 counted from 0: the pair is cut in two.
		"emoji cut by the boundary":          build(8000, map[int]string{3999: "😀"}),
		"emoji ending a record":              build(8000, map[int]string{3998: "😀"}),
		"spaces at the boundary":             build(8001, map[int]string{3996: "  \r\n \n  "}),
		"40,000 characters":                  build(40000, map[int]string{3999: "😀", 7999: "é\n", 35999: "🎉"}),
		"one record, longer than the column": build(4000, nil),
		"a NUL character":                    build(8000, map[int]string{10: "\x00", 4000: "\x00"}),
	} {
		for _, grouped := range []bool{true, false} {
			t.Run(fmt.Sprintf("%s/grouped=%v", name, grouped), func(t *testing.T) {
				s := openAlarmStore(t)
				events := insertRecords(t, s, "s1", statement, grouped)
				for _, e := range []Event{events[0], events[len(events)-1]} {
					got, err := s.EventParts(ctx, e)
					if err != nil {
						t.Fatal(err)
					}
					if len(got.Parts) != len(events) || got.JoinedStatement != statement {
						t.Fatalf("%d parts of %d, %d bytes joined, want %d: equal=%v", len(got.Parts), len(events),
							len(got.JoinedStatement), len(statement), got.JoinedStatement == statement)
					}
				}
			})
		}
	}
}

func TestFullRecordsAreCountedInUTF16Units(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	// 2,000 emoji fill a record although they are only 2,000 characters.
	events := insertRecords(t, s, "s1", strings.Repeat("😀", 2000)+"tail", false)
	short := insertRecords(t, s, "s2", strings.Repeat("😀", 1999), false)
	split, err := s.SplitPartIDs(ctx, append(events, short...))
	if err != nil {
		t.Fatal(err)
	}
	if len(split) != 2 || !split["s1-1"] || !split["s1-2"] {
		t.Fatalf("split = %v, want the two parts of s1", split)
	}
	records, err := s.partRecords(ctx, `WHERE instance_id = ?`, []any{"i1"})
	if err != nil {
		t.Fatal(err)
	}
	// What distinct_statements counts.
	if got := len(statementRuns(records)); got != 2 {
		t.Fatalf("distinct statements = %d, want 2", got)
	}
}
