package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestEventDetailSaysWhichStatementPartsAreMissing(t *testing.T) {
	full := strings.Repeat("a", 4000)
	type part struct {
		number     int
		text       string
		unreadable bool
	}
	p := func(n int, text string) part { return part{number: n, text: text} }
	for name, c := range map[string]struct {
		parts      []part
		incomplete bool
		missing    string
		end        bool
		joined     string
	}{
		"complete":         {[]part{p(1, full), p(2, "end")}, false, "[]", false, full + "end"},
		"short single":     {[]part{p(1, "select 1")}, false, "[]", false, "select 1"},
		"a gap":            {[]part{p(1, full), p(3, "end")}, true, "[{2 2}]", false, full + "end"},
		"first missing":    {[]part{p(3, "end")}, true, "[{1 2}]", false, "end"},
		"the end missing":  {[]part{p(1, full), p(2, full)}, true, "[]", true, full + full},
		"repeated numbers": {[]part{p(1, full), p(1, full), p(2, "end"), p(2, "end")}, false, "[]", false, full + "end"},
		"unreadable part": {[]part{p(1, full), {number: 2, text: "[unreadable audit record: statement]", unreadable: true}, p(3, "end")},
			true, "[{2 2}]", false, full + "end"},
	} {
		t.Run(name, func(t *testing.T) {
			h, st := newTestHandler(t)
			at := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
			for i, x := range c.parts {
				raw := map[string]any{"sequence_group_id": "0a", "sequence_number": x.number, "statement": x.text}
				if x.unreadable {
					raw["statement"], raw["unreadable"] = nil, []string{"statement"}
				}
				encoded, err := json.Marshal(raw)
				if err != nil {
					t.Fatal(err)
				}
				text := x.text
				if err := st.Insert(context.Background(), store.Event{ID: fmt.Sprintf("e%d", i), OccurredAt: at, ReceivedAt: at,
					InstanceID: "i1", Engine: "sql_server", Category: "dml", Action: "SELECT", Success: true, Severity: "info",
					SessionID: "s", SequenceNo: uint64(i + 1), Raw: string(encoded), Statement: &text}); err != nil {
					t.Fatal(err)
				}
			}
			var got struct {
				Joined     string `json:"joined_statement"`
				Incomplete *bool  `json:"statement_incomplete"`
				Missing    []struct {
					From int64 `json:"from"`
					To   int64 `json:"to"`
				} `json:"missing_parts"`
				End bool `json:"missing_end"`
			}
			if err := json.Unmarshal(get(t, h, "/api/events/e0").Body.Bytes(), &got); err != nil {
				t.Fatal(err)
			}
			if got.Incomplete == nil || *got.Incomplete != c.incomplete || fmt.Sprint(got.Missing) != c.missing || got.End != c.end {
				t.Errorf("incomplete = %v, missing = %v, end = %v", got.Incomplete, got.Missing, got.End)
			}
			if got.Joined != c.joined {
				t.Errorf("joined %d bytes, want %d", len(got.Joined), len(c.joined))
			}
		})
	}
}
