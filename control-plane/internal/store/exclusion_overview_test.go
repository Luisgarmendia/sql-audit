package store

import (
	"context"
	"testing"
	"time"
)

func TestExclusionOverviewUnionDisabledAndInstanceScope(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exInstance(t, s, "i1")
	exInstance(t, s, "i2")
	for i, e := range []struct {
		id, instance, principal string
	}{
		{"e1", "i1", "svc_a"},
		{"e2", "i1", "alice"},
		{"e3", "i2", "svc_b"},
		{"e4", "i2", "bob"},
	} {
		if err := s.Insert(ctx, Event{
			ID: e.id, OccurredAt: exNow.Add(-time.Minute), ReceivedAt: exNow,
			InstanceID: e.instance, Engine: "sqlserver", Category: "dml", Action: "SELECT",
			Principal: e.principal, Success: true, Severity: "info", SessionID: "s",
			SequenceNo: uint64(i + 1), Raw: "{}",
		}); err != nil {
			t.Fatal(err)
		}
	}
	i1, i2 := "i1", "i2"
	for _, r := range []ExclusionRule{
		{Scope: ExclusionScopeGlobal, Field: "principal", Pattern: "svc_*", Enabled: true},
		{Scope: ExclusionScopeGlobal, Field: "action", Pattern: "SELECT", Enabled: true},
		{Scope: ExclusionScopeInstance, InstanceID: &i1, Field: "principal", Pattern: "alice", Enabled: true},
		{Scope: ExclusionScopeInstance, InstanceID: &i2, Field: "principal", Pattern: "bob", Enabled: true},
		{Scope: ExclusionScopeGlobal, Field: "principal", Pattern: "*", Enabled: false},
	} {
		if _, err := s.CreateExclusion(ctx, r, exNow); err != nil {
			t.Fatal(err)
		}
	}
	rows := 10
	for _, r := range []AlarmRule{
		{Name: "any", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600, Enabled: true},
		{Name: "svc", Filter: AlarmFilter{Principal: &AlarmTextMatch{Value: "svc_a"}}, GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600, Enabled: true},
		{Name: "rows", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600, Enabled: true, RowsOver: &rows},
		{Name: "nobody", Filter: AlarmFilter{Principal: &AlarmTextMatch{Value: "nobody"}}, GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600, Enabled: true},
		{Name: "disabled", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600, Enabled: false},
	} {
		if _, err := s.CreateRule(ctx, r, exNow); err != nil {
			t.Fatal(err)
		}
	}
	check := func(instanceID, rng string, want ExclusionOverview) {
		t.Helper()
		got, err := s.ExclusionOverview(ctx, instanceID, rng, exNow)
		if err != nil {
			t.Fatal(err)
		}
		if got.Range != want.Range || got.ActiveRules != want.ActiveRules ||
			got.HiddenEvents != want.HiddenEvents || got.AffectedAlarms != want.AffectedAlarms ||
			got.Partial != want.Partial || !got.CoveredFrom.Equal(want.CoveredFrom) {
			t.Errorf("overview %q/%q = %+v, want %+v", instanceID, rng, got, want)
		}
	}
	check("", "24h", ExclusionOverview{Range: "24h", ActiveRules: 4, HiddenEvents: 4, AffectedAlarms: 2, CoveredFrom: exNow.Add(-24 * time.Hour)})
	check("i1", "24h", ExclusionOverview{Range: "24h", ActiveRules: 3, HiddenEvents: 2, AffectedAlarms: 2, CoveredFrom: exNow.Add(-24 * time.Hour)})
	check("", "all", ExclusionOverview{Range: "all", ActiveRules: 4, HiddenEvents: 4, AffectedAlarms: 2, CoveredFrom: exNow.Add(-time.Minute)})
	empty := exOpen(t)
	got, err := empty.ExclusionOverview(ctx, "", "24h", exNow)
	if err != nil {
		t.Fatal(err)
	}
	if got.ActiveRules != 0 || got.HiddenEvents != 0 || got.AffectedAlarms != 0 || got.Partial ||
		!got.CoveredFrom.Equal(exNow.Add(-24*time.Hour)) {
		t.Errorf("empty overview = %+v", got)
	}
}

func TestExclusionOverviewBudgetPartial(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exSeedMixed(t, s)
	for i := 0; i < 2; i++ {
		if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: ExclusionScopeGlobal, Field: "action", Pattern: "SELECT", Enabled: true}, exNow); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.CreateRule(ctx, AlarmRule{Name: "selects", Filter: AlarmFilter{Action: "SELECT"}, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 3600, Enabled: true}, exNow); err != nil {
		t.Fatal(err)
	}
	previewSettings(t, 14, 0)
	got, err := s.ExclusionOverview(ctx, "", "24h", exNow)
	if err != nil {
		t.Fatal(err)
	}
	if !got.Partial || !got.CoveredFrom.Equal(exNow.Add(-14*time.Minute)) || got.ActiveRules != 2 ||
		got.HiddenEvents != 11 || got.AffectedAlarms != 1 {
		t.Fatalf("partial overview = %+v", got)
	}
}
