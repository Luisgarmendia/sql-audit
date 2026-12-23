package store

import (
	"context"
	"strings"
	"testing"
	"time"
)

// No query of a rule with conditions scans audit_events, on a database that
// never ran ANALYZE.
func TestConditionQueryPlans(t *testing.T) {
	s := openPerfStore(t)
	ctx := context.Background()
	to := time.Date(2026, 2, 2, 12, 0, 0, 0, time.UTC)
	from := to.Add(-time.Hour)
	yes := true
	schedule := WorkingHours()
	for _, c := range []struct {
		name string
		rule AlarmRule
		want string // the search the grouped count must use
	}{
		{"bfok", AlarmRule{Filter: AlarmFilter{Category: "login", Action: "LOGIN_SUCCEEDED", Success: &yes},
			GroupBy: []string{"principal", "client_host"}, AfterFailures: &AlarmFailures{Count: 5, WindowSeconds: 300}},
			"idx_audit_events_category_occurred (category=? AND occurred_at>? AND occurred_at<?)"},
		{"offhours", AlarmRule{Filter: AlarmFilter{Category: "permission", Success: &yes},
			GroupBy: []string{"principal", "instance_id"}, OutsideSchedule: &schedule, TimeZone: time.UTC},
			"idx_audit_events_category_occurred (category=? AND occurred_at>? AND occurred_at<?)"},
	} {
		conds, args, err := s.ruleConditions(ctx, c.rule, from, to)
		if err != nil {
			t.Fatal(err)
		}
		cols := strings.Join(alarmGroupColumns(c.rule.GroupBy), ", ")
		plan := queryPlan(t, s, "SELECT "+cols+", COUNT(*), MAX(occurred_at) FROM audit_events WHERE "+
			strings.Join(conds, " AND ")+" GROUP BY "+cols, args...)
		t.Logf("%s count: %s", c.name, plan)
		if !strings.Contains(plan, c.want) || strings.Contains(plan, "SCAN audit_events") {
			t.Errorf("%s count plan = %q, want %q", c.name, plan, c.want)
		}
	}
	bounds := []any{from.Format(timeLayout), to.Format(timeLayout)}
	for _, c := range []struct {
		instance string
		scope    []any
	}{{"", nil}, {" AND instance_id = ?", []any{"i1"}}} {
		var args []any
		args = append(append(append(append(args, bounds...), c.scope...), bounds...), c.scope...)
		// the attempts are read per principal, or per instance, never all of them
		outer := principalIndex + " (<expr>=? AND occurred_at>? AND occurred_at<?)"
		if c.instance != "" {
			outer = "idx_audit_events_instance_occurred (instance_id=? AND occurred_at>? AND occurred_at<?)"
		}
		plan := queryPlan(t, s, successAfterFailuresSQL(c.instance), append(args, 5)...)
		t.Logf("attempts%s: %s", c.instance, plan)
		if strings.Contains(plan, "SCAN audit_events") || !strings.Contains(plan, outer) {
			t.Errorf("attempts%s plan = %q, want %q", c.instance, plan, outer)
		}
	}
}
