package store

import (
	"context"
	"errors"
	"testing"
	"time"
)

func TestQueryEventsForEvidenceBounded(t *testing.T) {
	ctx := context.Background()
	s := openPerfStore(t)
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	events := []Event{
		{ID: "cap-b", OccurredAt: base.Add(time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 2, Raw: `{}`},
		{ID: "cap-a", OccurredAt: base, ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 1, Raw: `{}`},
		{ID: "cap-c", OccurredAt: base.Add(2 * time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 3, Raw: `{}`},
	}
	if accepted, duplicates, rejected, err := s.InsertBatch(ctx, events); err != nil || accepted != 3 || duplicates != 0 || rejected != 0 {
		t.Fatalf("seed = %d/%d/%d err=%v", accepted, duplicates, rejected, err)
	}
	filter := EventFilter{From: base.Add(-time.Minute), To: base.Add(time.Hour)}
	got, err := s.QueryEventsForEvidenceBounded(ctx, filter, 3)
	if err != nil || len(got) != 3 || got[0].ID != "cap-a" || got[1].ID != "cap-b" || got[2].ID != "cap-c" {
		t.Fatalf("bounded at cap = %v len=%d err=%v, want chronological cap-a,cap-b,cap-c", eventIDs(got), len(got), err)
	}
	got, err = s.QueryEventsForEvidenceBounded(ctx, filter, 2)
	if !errors.Is(err, ErrEvidenceTooManyEvents) || len(got) != 0 {
		t.Fatalf("bounded over cap = len %d err=%v, want ErrEvidenceTooManyEvents", len(got), err)
	}
}

func TestIncidentEvidenceEventsBounded(t *testing.T) {
	ctx := context.Background()
	s := openPerfStore(t)
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	rule, err := s.CreateRule(ctx, AlarmRule{
		Name: "cap rule", Filter: AlarmFilter{Category: "login"}, GroupBy: []string{"principal"},
		Threshold: 3, WindowSeconds: 600, NotifyChannel: "log", Enabled: true,
	}, base.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	key, err := GroupKey(rule.GroupBy, []string{"alice"})
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, rule.ID, key, 3, base, base)
	if err != nil {
		t.Fatal(err)
	}
	events := []Event{
		{ID: "inc-a", OccurredAt: base, ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 1, Raw: `{}`},
		{ID: "inc-b", OccurredAt: base.Add(time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 2, Raw: `{}`},
		{ID: "inc-c", OccurredAt: base.Add(2 * time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 3, Raw: `{}`},
	}
	if accepted, duplicates, rejected, err := s.InsertBatch(ctx, events); err != nil || accepted != 3 || duplicates != 0 || rejected != 0 {
		t.Fatalf("seed = %d/%d/%d err=%v", accepted, duplicates, rejected, err)
	}
	sc := IncidentScope{Rule: rule, IncidentID: inc.ID, GroupKey: key, From: base.Add(-10 * time.Minute), To: base.Add(10 * time.Minute)}
	got, err := s.IncidentEvidenceEventsBounded(ctx, sc, 3)
	if err != nil || len(got) != 3 || got[0].ID != "inc-a" || got[1].ID != "inc-b" || got[2].ID != "inc-c" {
		t.Fatalf("bounded incident at cap = %v len=%d err=%v", eventIDs(got), len(got), err)
	}
	got, err = s.IncidentEvidenceEventsBounded(ctx, sc, 2)
	if !errors.Is(err, ErrEvidenceTooManyEvents) || len(got) != 0 {
		t.Fatalf("bounded incident over cap = len %d err=%v, want ErrEvidenceTooManyEvents", len(got), err)
	}
}
