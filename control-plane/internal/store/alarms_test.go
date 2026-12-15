package store

import (
	"context"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func openAlarmStore(t *testing.T) *Store {
	t.Helper()
	s, err := Open(filepath.Join(t.TempDir(), "alarms.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s
}

func TestAlarmRuleCRUD(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	in := AlarmRule{
		Name:          "failed logins",
		Filter:        AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy:       []string{"principal", "instance_id"},
		Threshold:     5,
		WindowSeconds: 600,
		NotifyChannel: "webhook",
		NotifyTarget:  "http://example.invalid/hook",
		Enabled:       true,
	}
	r, err := s.CreateRule(ctx, in, now)
	if err != nil {
		t.Fatal(err)
	}
	if r.ID == "" || !r.CreatedAt.Equal(now) {
		t.Fatalf("unexpected rule %+v", r)
	}
	rules, err := s.ListRules(ctx)
	if err != nil || len(rules) != 1 {
		t.Fatalf("list = %+v, %v", rules, err)
	}
	got := rules[0]
	if got.Name != in.Name || got.Filter != in.Filter || len(got.GroupBy) != 2 || got.GroupBy[0] != "principal" ||
		got.Threshold != 5 || got.WindowSeconds != 600 || !got.Enabled || got.NotifyTarget != in.NotifyTarget {
		t.Fatalf("round trip mismatch %+v", got)
	}

	if err := s.SetRuleEnabled(ctx, r.ID, false); err != nil {
		t.Fatal(err)
	}
	rules, _ = s.ListRules(ctx)
	if rules[0].Enabled {
		t.Fatal("rule still enabled")
	}
	if err := s.SetRuleEnabled(ctx, "nope", true); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("err = %v, want ErrAlarmNotFound", err)
	}

	t.Run("rejects invalid rules and stores nothing", func(t *testing.T) {
		bad := []AlarmRule{
			{Name: "x", GroupBy: []string{"principal"}, Threshold: 0, WindowSeconds: 60},
			{Name: "x", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 0},
			{Name: "x", GroupBy: []string{"principal; DROP TABLE audit_events"}, Threshold: 1, WindowSeconds: 60},
			{Name: "x", GroupBy: nil, Threshold: 1, WindowSeconds: 60},
			{Name: "", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 60},
		}
		for i, b := range bad {
			if _, err := s.CreateRule(ctx, b, now); err == nil {
				t.Fatalf("case %d: expected error", i)
			}
		}
		rules, _ := s.ListRules(ctx)
		if len(rules) != 1 {
			t.Fatalf("rules = %d, want 1", len(rules))
		}
	})

	t.Run("delete removes rule and its incidents", func(t *testing.T) {
		if _, err := s.OpenIncident(ctx, r.ID, "k", 5, now, now); err != nil {
			t.Fatal(err)
		}
		if err := s.DeleteRule(ctx, r.ID); err != nil {
			t.Fatal(err)
		}
		if rules, _ := s.ListRules(ctx); len(rules) != 0 {
			t.Fatalf("rules = %d", len(rules))
		}
		if inc, _ := s.ListIncidents(ctx, ""); len(inc) != 0 {
			t.Fatalf("incidents = %d", len(inc))
		}
		if err := s.DeleteRule(ctx, r.ID); !errors.Is(err, ErrAlarmNotFound) {
			t.Fatalf("err = %v", err)
		}
	})
}

func TestAlarmIncidentLifecycle(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, "k1", 5, now, now)
	if err != nil {
		t.Fatal(err)
	}
	if inc.Status != IncidentOpen || inc.EventCount != 5 || inc.ClosedAt != nil {
		t.Fatalf("unexpected %+v", inc)
	}
	if _, err := s.OpenIncident(ctx, r.ID, "k1", 6, now, now); !errors.Is(err, ErrIncidentActive) {
		t.Fatalf("err = %v, want ErrIncidentActive", err)
	}
	if list, _ := s.ListIncidents(ctx, r.ID); len(list) != 1 || list[0].EventCount != 5 {
		t.Fatalf("list = %+v", list)
	}

	later := now.Add(time.Minute)
	if err := s.UpdateIncident(ctx, inc.ID, 7, later); err != nil {
		t.Fatal(err)
	}
	if err := s.AckIncident(ctx, inc.ID); err != nil {
		t.Fatal(err)
	}
	list, _ := s.ListIncidents(ctx, r.ID, IncidentAcknowledged)
	if len(list) != 1 || list[0].EventCount != 7 || !list[0].LastEventAt.Equal(later) {
		t.Fatalf("list = %+v", list)
	}
	if err := s.ResolveIncident(ctx, inc.ID, later); err != nil {
		t.Fatal(err)
	}
	list, _ = s.ListIncidents(ctx, r.ID, IncidentResolved)
	if len(list) != 1 || list[0].ClosedAt == nil || !list[0].ClosedAt.Equal(later) {
		t.Fatalf("list = %+v", list)
	}
	if err := s.AckIncident(ctx, inc.ID); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("ack resolved: err = %v", err)
	}
	// a resolved incident does not block a new one for the same key
	if _, err := s.OpenIncident(ctx, r.ID, "k1", 5, later, later); err != nil {
		t.Fatal(err)
	}
}

func TestGetRuleAndIncident(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	got, err := s.GetRule(ctx, r.ID)
	if err != nil || got.ID != r.ID || got.Name != "r" || !got.Enabled {
		t.Fatalf("GetRule = %+v, %v", got, err)
	}
	if _, err := s.GetRule(ctx, "nope"); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("missing rule err = %v", err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, "k", 3, now, now)
	if err != nil {
		t.Fatal(err)
	}
	gi, err := s.GetIncident(ctx, inc.ID)
	if err != nil || gi.ID != inc.ID || gi.EventCount != 3 || gi.Status != IncidentOpen {
		t.Fatalf("GetIncident = %+v, %v", gi, err)
	}
	if _, err := s.GetIncident(ctx, "nope"); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("missing incident err = %v", err)
	}
}

func TestCreateRuleValidationIsTyped(t *testing.T) {
	s := openAlarmStore(t)
	_, err := s.CreateRule(context.Background(), AlarmRule{Name: "r", GroupBy: []string{"bogus"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log"}, time.Now())
	if !errors.Is(err, ErrInvalidAlarmRule) {
		t.Fatalf("err = %v, want ErrInvalidAlarmRule", err)
	}
}
