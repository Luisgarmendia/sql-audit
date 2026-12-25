package rules

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func addMaintenance(t *testing.T, f *fixture, instanceID *string, start, end time.Time) store.MaintenanceWindow {
	t.Helper()
	if instanceID != nil {
		if err := f.s.CreateInstance(context.Background(), store.InstanceRecord{
			ID: *instanceID, Name: *instanceID, Engine: "sql_server", Host: "localhost", Port: 1433,
			Environment: "dev", Categories: "login,ddl",
		}); err != nil && !errors.Is(err, store.ErrInstanceExists) {
			t.Fatalf("create instance %s: %v", *instanceID, err)
		}
	}
	w, err := f.s.CreateMaintenanceWindow(context.Background(), store.MaintenanceWindow{
		InstanceID: instanceID, StartsAt: start, EndsAt: end, Note: "maintenance",
	}, start)
	if err != nil {
		t.Fatal(err)
	}
	return w
}

func TestMaintenanceGlobalWindowSuppressesThenReturnsToNormal(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	r := f.rule("log", "", true)
	addMaintenance(t, f, nil, now, now.Add(10*time.Minute))
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	if err := engine(f, rec).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	incs, _ := f.s.ListIncidents(ctx, "")
	if len(incs) != 1 || incs[0].Status != store.IncidentOpen || incs[0].NotifiedAt != nil || rec.count() != 0 {
		t.Fatalf("inside window incidents=%+v notifications=%d", incs, rec.count())
	}
	// Events outside the window open and notify normally after it ends.
	f2 := newFixture(t)
	r2 := f2.rule("log", "", true)
	addMaintenance(t, f2, nil, now, now.Add(10*time.Minute))
	f2.failures("alice", "i1", 5, now.Add(9*time.Minute))
	rec2 := &recorder{}
	atEnd := now.Add(10 * time.Minute) // ends_at is exclusive
	if err := engine(f2, rec2).Evaluate(ctx, atEnd); err != nil {
		t.Fatal(err)
	}
	incs2, _ := f2.s.ListIncidents(ctx, "")
	if len(incs2) != 1 || incs2[0].NotifiedAt == nil || rec2.count() != 1 {
		t.Fatalf("at window end incidents=%+v notifications=%d (rule %s)", incs2, rec2.count(), r2.ID)
	}
	_ = r
}

func TestMaintenanceMatchingRules(t *testing.T) {
	ctx := context.Background()
	inst := func(s string) *string { return &s }
	run := func(t *testing.T, filter store.AlarmFilter, groupBy []string, windowInstance *string, ruleInstance string, events map[string]int) (incidents, notifications int) {
		t.Helper()
		f := newFixture(t)
		r, err := f.s.CreateRule(ctx, store.AlarmRule{
			Name: "r", Filter: filter, GroupBy: groupBy, Threshold: 5, WindowSeconds: 600,
			NotifyChannel: "log", Enabled: true,
		}, now.Add(-time.Hour))
		if err != nil {
			t.Fatal(err)
		}
		addMaintenance(t, f, windowInstance, now, now.Add(10*time.Minute))
		for instance, n := range events {
			f.failures("alice", instance, n, now.Add(-time.Second))
		}
		rec := &recorder{}
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		_ = r
		incs, _ := f.s.ListIncidents(ctx, "")
		return len(incs), rec.count()
	}
	t.Run("global matches", func(t *testing.T) {
		inc, n := run(t, store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"}, []string{"principal"}, nil, "", map[string]int{"i1": 5})
		if inc != 1 || n != 0 {
			t.Fatalf("incidents=%d notifications=%d", inc, n)
		}
	})
	t.Run("filter instance matches", func(t *testing.T) {
		inc, n := run(t, store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED", Instance: "i1"}, []string{"principal"}, inst("i1"), "i1", map[string]int{"i1": 5})
		if inc != 1 || n != 0 {
			t.Fatalf("incidents=%d notifications=%d", inc, n)
		}
	})
	t.Run("unscoped rule not suppressed by instance window", func(t *testing.T) {
		inc, n := run(t, store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"}, []string{"principal"}, inst("i1"), "", map[string]int{"i1": 5})
		if inc != 1 || n != 1 {
			t.Fatalf("incidents=%d notifications=%d", inc, n)
		}
	})
	t.Run("group instance matches only that instance", func(t *testing.T) {
		inc, n := run(t, store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"}, []string{"instance_id"}, inst("i1"), "", map[string]int{"i1": 5, "i2": 5})
		if inc != 2 || n != 1 {
			t.Fatalf("incidents=%d notifications=%d, want 2 and 1", inc, n)
		}
	})
	t.Run("filter other instance not suppressed", func(t *testing.T) {
		inc, n := run(t, store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED", Instance: "i2"}, []string{"principal"}, inst("i1"), "i2", map[string]int{"i2": 5})
		if inc != 1 || n != 1 {
			t.Fatalf("incidents=%d notifications=%d", inc, n)
		}
	})
}

func TestMaintenanceSuppressesBaselineRule(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	r, err := templateByID(t, "baseline").Rule(TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	created, err := f.s.CreateRule(ctx, r, now.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	inst := "i1"
	addMaintenance(t, f, &inst, now, now.Add(10*time.Minute))
	baselineSnapshot(f.s, "i1", now.Add(-time.Hour), `{"value":0,"is_advanced":false}`)
	baselineSnapshot(f.s, "i1", now.Add(-time.Minute), `{"value":1,"is_advanced":false}`)
	rec := &recorder{}
	f.tick(rec, now)
	incs := f.incidents(created)
	if len(incs) != 1 || incs[0].EventCount != 1 || incs[0].NotifiedAt != nil || rec.count() != 0 {
		t.Fatalf("inside baseline window incidents=%+v notifications=%d", incs, rec.count())
	}
	changes, err := f.s.BaselineIncidentChanges(ctx, incs[0].ID)
	if err != nil || len(changes) != 1 {
		t.Fatalf("changes still covered: %+v %v", changes, err)
	}
	// Resolve and make a new change after the window: notification returns.
	if err := f.s.ResolveIncident(ctx, incs[0].ID, now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	f.tick(rec, now.Add(time.Minute))
	baselineSnapshot(f.s, "i1", now.Add(11*time.Minute), `{"value":2,"is_advanced":false}`)
	f.tick(rec, now.Add(12*time.Minute))
	incs = f.incidents(created)
	if len(incs) != 2 || rec.count() != 1 || !strings.Contains(strings.Join(rec.ns[0].Lines, "\n"), "xp_cmdshell") {
		t.Fatalf("after baseline window incidents=%+v notifications=%d", incs, rec.count())
	}
}
