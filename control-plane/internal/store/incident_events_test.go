package store

import (
	"context"
	"testing"
	"time"
)

func TestIncidentDistinctStatements(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	rule, err := s.CreateRule(ctx, AlarmRule{
		Name: "r", Filter: AlarmFilter{Category: "login"}, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 600, NotifyChannel: "log", Enabled: true,
	}, time.Date(2026, 4, 1, 9, 0, 0, 0, time.UTC))
	if err != nil {
		t.Fatal(err)
	}
	t0 := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	events := []Event{
		{ID: "e1", OccurredAt: t0, SessionID: "s1", SequenceNo: 1, Statement: fullPart("select")},
		{ID: "e2", OccurredAt: t0, SessionID: "s1", SequenceNo: 2},
		{ID: "e3", OccurredAt: t0, SessionID: "s2", SequenceNo: 3},
		{ID: "e4", OccurredAt: t0.Add(time.Minute), SessionID: "s1", SequenceNo: 4},
		{ID: "e5", OccurredAt: t0.Add(2 * time.Hour), SessionID: "s1", SequenceNo: 5},
	}
	for i := range events {
		events[i].ReceivedAt = events[i].OccurredAt
		events[i].InstanceID = "i1"
		events[i].Engine = "sql_server"
		events[i].Category = "login"
		events[i].Action = "LOGIN_FAILED"
		events[i].Principal = "p"
		events[i].Severity = "info"
		events[i].Raw = "{}"
		if err := s.Insert(ctx, events[i]); err != nil {
			t.Fatalf("insert %s: %v", events[i].ID, err)
		}
	}
	sc := IncidentScope{Rule: rule, GroupKey: `{"principal":"p"}`, From: t0.Add(-time.Minute), To: t0.Add(time.Hour)}
	n, err := s.IncidentDistinctStatements(ctx, sc)
	if err != nil {
		t.Fatal(err)
	}
	if n != 3 {
		t.Fatalf("distinct statements = %d, want 3", n)
	}
	b, err := s.IncidentBreakdown(ctx, sc)
	if err != nil {
		t.Fatal(err)
	}
	if b.Total != 4 || b.DistinctStatements != 3 {
		t.Fatalf("breakdown total %d distinct %d, want 4 and 3", b.Total, b.DistinctStatements)
	}
}

func TestIncidentScopeRejectsUnknownGroupFields(t *testing.T) {
	s := openAlarmStore(t)
	at := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	for _, key := range []string{`{"statement":"x"}`, `{"principal":"a" OR 1=1}`, `not json`} {
		sc := IncidentScope{Rule: AlarmRule{GroupBy: []string{"principal"}}, GroupKey: key, From: at, To: at.Add(time.Hour)}
		if _, _, err := s.IncidentEvents(context.Background(), sc, 10, 0); err == nil {
			t.Errorf("IncidentEvents(%s) accepted the group key", key)
		}
		if _, err := s.IncidentBreakdown(context.Background(), sc); err == nil {
			t.Errorf("IncidentBreakdown(%s) accepted the group key", key)
		}
	}
}
