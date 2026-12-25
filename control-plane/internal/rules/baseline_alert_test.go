package rules

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func baselineSnapshot(s *store.Store, id string, at time.Time, cfg string, extra ...store.BaselineItem) {
	// ReplaceBaseline uses ctx directly; tests are single goroutine.
	items := []store.BaselineItem{{Section: "server_config", Key: "xp_cmdshell", Value: cfg}}
	items = append(items, extra...)
	if _, err := s.ReplaceBaseline(context.Background(), id, items, at); err != nil {
		panic(err)
	}
}

func TestBaselineRuleSeedsThenAlertsAndNeverRefires(t *testing.T) {
	f := newFixture(t)
	r, err := templateByID(t, "baseline").Rule(TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	created, err := f.s.CreateRule(context.Background(), r, now)
	if err != nil {
		t.Fatal(err)
	}
	// First snapshot seeds the baseline: no change and no incident.
	baselineSnapshot(f.s, "i1", now.Add(-time.Hour), `{"value":0,"is_advanced":false}`)
	rec := &recorder{}
	f.tick(rec, now)
	if inc := f.incidents(created); len(inc) != 0 || rec.count() != 0 {
		t.Fatalf("seed opened incidents = %+v notifications = %d", inc, rec.count())
	}

	// Second snapshot changes xp_cmdshell: one incident with one change and a
	// notification line with before, after and rollback.
	baselineSnapshot(f.s, "i1", now.Add(-time.Minute), `{"value":1,"is_advanced":false}`)
	f.tick(rec, now)
	incs := f.incidents(created)
	if len(incs) != 1 || rec.count() != 1 || incs[0].EventCount != 1 || incs[0].GroupKey != `{"instance_id":"i1"}` {
		t.Fatalf("incidents = %+v notifications = %d", incs, rec.count())
	}
	changes, err := f.s.BaselineIncidentChanges(context.Background(), incs[0].ID)
	if err != nil || len(changes) != 1 || changes[0].Key != "xp_cmdshell" {
		t.Fatalf("incident changes = %+v, err %v", changes, err)
	}
	line := strings.Join(rec.ns[0].Lines, "\n")
	for _, want := range []string{"server_config", "xp_cmdshell", `{"value":0`, `{"value":1`, "sp_configure", "→"} {
		if !strings.Contains(line, want) {
			t.Errorf("notification lines %q missing %q", line, want)
		}
	}

	// The incident resolves after a full quiet window.
	f.tick(rec, now.Add(3601*time.Second))
	incs = f.incidents(created)
	if len(incs) != 1 || incs[0].Status != store.IncidentResolved {
		t.Fatalf("expected resolved: %+v", incs)
	}
	// Covered changes never count again.
	f.tick(rec, now.Add(7201*time.Second))
	if incs := f.incidents(created); len(incs) != 1 || rec.count() != 1 {
		t.Fatalf("covered change refired: incidents=%d notifications=%d", len(incs), rec.count())
	}
	// A later snapshot with another change opens a new incident with only it.
	baselineSnapshot(f.s, "i1", now.Add(8000*time.Second), `{"value":0,"is_advanced":false}`)
	f.tick(rec, now.Add(8001*time.Second))
	incs = f.incidents(created)
	if len(incs) != 2 || rec.count() != 2 || incs[0].Status != store.IncidentOpen || incs[0].EventCount != 1 {
		t.Fatalf("new change = %+v notifications = %d", incs, rec.count())
	}
}

func TestBaselineRuleUpdatesActiveIncidentAndPreview(t *testing.T) {
	f := newFixture(t)
	r, err := templateByID(t, "baseline").Rule(TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	created, err := f.s.CreateRule(context.Background(), r, now)
	if err != nil {
		t.Fatal(err)
	}
	baselineSnapshot(f.s, "i1", now.Add(-time.Hour), `{"value":0,"is_advanced":false}`)
	baselineSnapshot(f.s, "i1", now.Add(-2*time.Minute), `{"value":1,"is_advanced":false}`)
	rec := &recorder{}
	f.tick(rec, now)
	incs := f.incidents(created)
	if len(incs) != 1 || incs[0].EventCount != 1 {
		t.Fatalf("initial = %+v", incs)
	}
	// Another change while active updates the same incident, no new notification.
	baselineSnapshot(f.s, "i1", now.Add(-time.Minute), `{"value":2,"is_advanced":false}`,
		store.BaselineItem{Section: "logins", Key: "sa", Value: `{"name":"sa","type":"SQL_LOGIN","disabled":true,"default_database":"master"}`})
	f.tick(rec, now.Add(30*time.Second))
	incs = f.incidents(created)
	if len(incs) != 1 || rec.count() != 1 || incs[0].EventCount != 3 {
		t.Fatalf("updated = %+v notifications = %d", incs, rec.count())
	}
	// Preview counts changes in range and all.
	p, err := f.s.PreviewAlarmRule(context.Background(), created, "all", now.Add(30*time.Second))
	if err != nil || p.Matched != 3 || p.Total != 3 || p.BreachingGroups != 1 {
		t.Fatalf("preview = %+v, err %v", p, err)
	}
}
