package store

import (
	"context"
	"errors"
	"testing"
	"time"
)

func TestIncidentAttribution(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, "k", 1, now, now)
	if err != nil {
		t.Fatal(err)
	}
	ackAt, resAt := now.Add(time.Minute), now.Add(2*time.Minute)
	if err := s.AckIncidentBy(ctx, inc.ID, "Ana", ackAt); err != nil {
		t.Fatal(err)
	}
	got, _ := s.GetIncident(ctx, inc.ID)
	if got.AcknowledgedBy == nil || *got.AcknowledgedBy != "Ana" || got.AcknowledgedAt == nil || !got.AcknowledgedAt.Equal(ackAt) ||
		got.ResolvedBy != nil || got.ResolvedAt != nil {
		t.Fatalf("after ack = %+v", got)
	}
	if err := s.ResolveIncidentBy(ctx, inc.ID, IncidentActorSystem, resAt); err != nil {
		t.Fatal(err)
	}
	got, _ = s.GetIncident(ctx, inc.ID)
	if got.ResolvedBy == nil || *got.ResolvedBy != "sistema" || got.ResolvedAt == nil || !got.ResolvedAt.Equal(resAt) ||
		got.ClosedAt == nil || !got.ClosedAt.Equal(resAt) || *got.AcknowledgedBy != "Ana" {
		t.Fatalf("after resolve = %+v", got)
	}
	// a second ack must not overwrite the first actor
	if err := s.AckIncidentBy(ctx, inc.ID, "Bob", resAt); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("ack resolved err = %v", err)
	}
	if again, _ := s.GetIncident(ctx, inc.ID); *again.AcknowledgedBy != "Ana" {
		t.Fatalf("actor overwritten: %+v", again)
	}
}

func TestIncidentNotes(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, _ := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	inc, _ := s.OpenIncident(ctx, r.ID, "k", 1, now, now)
	other, _ := s.OpenIncident(ctx, r.ID, "k2", 1, now, now)

	second, err := s.AddIncidentNote(ctx, inc.ID, "Bob", "second", now.Add(time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	first, err := s.AddIncidentNote(ctx, inc.ID, "Ana", "first", now)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.AddIncidentNote(ctx, other.ID, "Ana", "elsewhere", now); err != nil {
		t.Fatal(err)
	}
	if first.ID == "" || first.IncidentID != inc.ID || first.Author != "Ana" || first.Text != "first" || !first.CreatedAt.Equal(now) {
		t.Fatalf("note = %+v", first)
	}
	notes, err := s.ListIncidentNotes(ctx, inc.ID)
	if err != nil || len(notes) != 2 || notes[0].ID != first.ID || notes[1].ID != second.ID {
		t.Fatalf("notes = %+v, %v; want oldest first", notes, err)
	}
	if _, err := s.AddIncidentNote(ctx, "nope", "Ana", "x", now); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("unknown incident err = %v", err)
	}
}

func TestDeleteRuleRemovesIncidentNotes(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	mk := func(name string) (AlarmRule, Incident) {
		r, err := s.CreateRule(ctx, AlarmRule{Name: name, GroupBy: []string{"principal"}, Threshold: 1,
			WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
		if err != nil {
			t.Fatal(err)
		}
		inc, err := s.OpenIncident(ctx, r.ID, "k", 1, now, now)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.AddIncidentNote(ctx, inc.ID, "Ana", "n", now); err != nil {
			t.Fatal(err)
		}
		return r, inc
	}
	r1, inc1 := mk("one")
	_, inc2 := mk("two")
	if err := s.DeleteRule(ctx, r1.ID); err != nil {
		t.Fatal(err)
	}
	if n, err := s.ListIncidentNotes(ctx, inc1.ID); err != nil || len(n) != 0 {
		t.Fatalf("deleted rule notes = %+v, %v", n, err)
	}
	if n, err := s.ListIncidentNotes(ctx, inc2.ID); err != nil || len(n) != 1 {
		t.Fatalf("other rule notes = %+v, %v; want 1", n, err)
	}
}
