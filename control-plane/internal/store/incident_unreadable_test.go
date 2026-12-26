package store

import (
	"context"
	"testing"
	"time"
)

func TestIncidentUnreadableRecordEvents(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	t0 := time.Date(2026, 4, 2, 10, 0, 0, 0, time.UTC)
	rule, err := s.CreateRule(ctx, AlarmRule{
		Name: "successful logins", Filter: AlarmFilter{Category: "login", Action: "LOGIN_SUCCEEDED"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 600, NotifyChannel: "log", Enabled: true,
	}, t0.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	unreadable := rule
	unreadable.Filter.Action = "UNREADABLE_RECORD"
	key, err := GroupKey(rule.GroupBy, []string{"sa"})
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, rule.ID, key, 2, t0, t0)
	if err != nil {
		t.Fatal(err)
	}
	statement := func(s string) *string { return &s }
	seq := uint64(0)
	insert := func(id string, at time.Time, action, principal string, success bool) {
		seq++
		e := Event{
			ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: "login", Action: action, Principal: principal, Success: success,
			Severity: "info", SequenceNo: seq, Raw: "{}", Statement: statement("SELECT " + id),
		}
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", id, err)
		}
	}
	readable := "readable"
	unread := "unread"
	insert(readable, t0.Add(-2*time.Minute), "LOGIN_SUCCEEDED", "sa", true)
	insert(unread, t0.Add(-time.Minute), "UNREADABLE_RECORD", "sa", true)
	// Other principal and out-of-range records stay out.
	insert("other-principal", t0.Add(-time.Minute), "UNREADABLE_RECORD", "bob", true)
	insert("out-of-range", t0.Add(-20*time.Minute), "LOGIN_SUCCEEDED", "sa", true)

	from, to := t0.Add(-10*time.Minute), t0.Add(10*time.Minute)
	sc := IncidentScope{
		Rule: rule, Rules: []AlarmRule{rule, unreadable},
		IncidentID: inc.ID, GroupKey: key, From: from, To: to,
	}
	events, total, err := s.IncidentEvents(ctx, sc, 10, 0)
	if err != nil {
		t.Fatal(err)
	}
	if total != 2 || len(events) != 2 || events[0].ID != unread || events[1].ID != readable {
		t.Fatalf("events = %v total %d, want [%s %s]", eventIDs(events), total, unread, readable)
	}
	breakdown, err := s.IncidentBreakdown(ctx, sc)
	if err != nil {
		t.Fatal(err)
	}
	if breakdown.Total != 2 || breakdown.DistinctStatements != 2 {
		t.Fatalf("breakdown total %d distinct %d, want 2 and 2", breakdown.Total, breakdown.DistinctStatements)
	}
	actions := map[string]int{}
	for _, a := range breakdown.Actions {
		actions[a.Value] = a.Count
	}
	if actions["LOGIN_SUCCEEDED"] != 1 || actions["UNREADABLE_RECORD"] != 1 || len(actions) != 2 {
		t.Fatalf("breakdown actions = %v", breakdown.Actions)
	}
	series := 0
	for _, n := range breakdown.SeriesCounts {
		series += n
	}
	if series != 2 {
		t.Fatalf("series sum = %d, want 2", series)
	}
	distinct, err := s.IncidentDistinctStatements(ctx, sc)
	if err != nil {
		t.Fatal(err)
	}
	if distinct != 2 {
		t.Fatalf("distinct statements = %d, want 2", distinct)
	}
	evidence, err := s.IncidentEvidenceEvents(ctx, sc)
	if err != nil {
		t.Fatal(err)
	}
	if len(evidence) != 2 || evidence[0].ID != readable || evidence[1].ID != unread {
		t.Fatalf("evidence = %v, want [%s %s]", eventIDs(evidence), readable, unread)
	}

	// A caller that only sets Rule keeps its single-form scope.
	single := sc
	single.Rules = nil
	events, total, err = s.IncidentEvents(ctx, single, 10, 0)
	if err != nil {
		t.Fatal(err)
	}
	if total != 1 || len(events) != 1 || events[0].ID != readable {
		t.Fatalf("single-form events = %v total %d, want [%s]", eventIDs(events), total, readable)
	}
}

func eventIDs(events []Event) []string {
	ids := make([]string, len(events))
	for i := range events {
		ids[i] = events[i].ID
	}
	return ids
}
