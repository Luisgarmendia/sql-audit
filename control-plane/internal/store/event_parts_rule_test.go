package store

import (
	"context"
	"strconv"
	"strings"
	"testing"
	"time"
)

// partEvent is one audit event of a session at one instant.
type partEvent struct {
	id, action, object, principal, database, statement, raw string
	seq                                                     uint64
}

func insertParts(t *testing.T, s *Store, events []partEvent) map[string]Event {
	t.Helper()
	at := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	out := map[string]Event{}
	for i, p := range events {
		object, database, statement := p.object, p.database, p.statement
		e := Event{ID: p.id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server", Category: "dml",
			Action: p.action, Principal: p.principal, ObjectName: &object, DatabaseName: &database, Success: true,
			Severity: "info", SessionID: "s", SequenceNo: p.seq, Raw: p.raw, Statement: &statement}
		if e.Action == "" {
			e.Action = "SELECT"
		}
		if e.Principal == "" {
			e.Principal = "p"
		}
		if e.SequenceNo == 0 {
			e.SequenceNo = uint64(i + 1)
		}
		if e.Raw == "" {
			e.Raw = "{}"
		}
		if err := s.Insert(context.Background(), e); err != nil {
			t.Fatal(err)
		}
		out[p.id] = e
	}
	return out
}

// Events share a session and a time without being parts of one statement: a
// batch reading several tables. Only real parts are joined, marked and counted
// once.
func TestStatementParts(t *testing.T) {
	full := strings.Repeat("a", 4000)
	wide := strings.Repeat("é", 4000)
	// as the agent stores a record over 4096 bytes: cut, with the whole in raw
	cut := func(id string) partEvent {
		return partEvent{id: id, statement: strings.Repeat("é", 2048) + " [truncated]", raw: `{"statement":"` + wide + `"}`}
	}
	group := func(id, group string, number int, statement string) partEvent {
		return partEvent{id: id, statement: statement,
			raw: `{"sequence_group_id":"` + group + `","sequence_number":` + strconv.Itoa(number) + `}`}
	}
	for name, c := range map[string]struct {
		events   []partEvent
		want     string // the parts of the event "a", in order
		distinct int
	}{
		"one batch, several tables": {[]partEvent{
			{id: "a", object: "dbo.t1", statement: "select * from t1, t2, t3"},
			{id: "b", object: "dbo.t2", statement: "select * from t1, t2, t3"},
			{id: "c", object: "dbo.t3", statement: "select * from t1, t2, t3"},
		}, "a", 3},
		"short parts of one object": {[]partEvent{{id: "a", statement: "SELECT *"}, {id: "b", statement: "FROM t"}}, "a", 2},
		"full parts":                {[]partEvent{{id: "a", statement: full}, {id: "b", statement: full}, {id: "c", statement: "end"}}, "a,b,c", 1},
		"full parts stored cut":     {[]partEvent{cut("a"), {id: "b", statement: "end"}}, "a,b", 1},
		"a part under the maximum":  {[]partEvent{{id: "a", statement: full[1:]}, {id: "b", statement: "end"}}, "a", 2},
		"other object":              {[]partEvent{{id: "a", statement: full, object: "x"}, {id: "b", statement: "end", object: "y"}}, "a", 2},
		"other action":              {[]partEvent{{id: "a", statement: full}, {id: "b", statement: "end", action: "UPDATE"}}, "a", 2},
		"other principal":           {[]partEvent{{id: "a", statement: full}, {id: "b", statement: "end", principal: "q"}}, "a", 2},
		"other database":            {[]partEvent{{id: "a", statement: full, database: "x"}, {id: "b", statement: "end", database: "y"}}, "a", 2},
		"a gap in the sequence":     {[]partEvent{{id: "a", statement: full, seq: 1}, {id: "b", statement: "end", seq: 3}}, "a", 2},
		"one group, by its numbers": {[]partEvent{group("b", "0a", 2, "FROM t"), group("a", "0a", 1, "SELECT *"), group("c", "0b", 1, "other")}, "a,b", 2},
		"a group each":              {[]partEvent{group("a", "0a", 1, full), group("b", "0b", 1, full)}, "a", 2},
		"a repeated number":         {[]partEvent{group("a", "00", 1, full), group("b", "00", 1, full)}, "a", 2},
		"only one side has a group": {[]partEvent{{id: "a", statement: full}, group("b", "0a", 1, "end")}, "a", 2},
	} {
		t.Run(name, func(t *testing.T) {
			ctx := context.Background()
			s := openPerfStore(t)
			events := insertParts(t, s, c.events)
			got, err := s.EventParts(ctx, events["a"])
			if err != nil {
				t.Fatal(err)
			}
			if ids := partIDs(got); ids != c.want {
				t.Errorf("parts = %s, want %s", ids, c.want)
			}
			var all []Event
			for _, e := range events {
				all = append(all, e)
			}
			marked, err := s.SplitPartIDs(ctx, all)
			if err != nil {
				t.Fatal(err)
			}
			if marked["a"] != strings.Contains(c.want, ",") {
				t.Errorf("marked = %v, want a marked only with parts", marked)
			}
			at := events["a"].OccurredAt
			n, err := s.IncidentDistinctStatements(ctx, IncidentScope{
				Rule: AlarmRule{GroupBy: []string{"instance_id"}}, GroupKey: `{"instance_id":"i1"}`,
				From: at, To: at.Add(time.Second)})
			if err != nil || n != c.distinct {
				t.Errorf("distinct statements = %d, %v, want %d", n, err, c.distinct)
			}
		})
	}
}
