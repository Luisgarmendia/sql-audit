package store

import (
	"context"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
)

func login(t *testing.T, s *Store, n int, principal string, at time.Time) {
	t.Helper()
	host := "h"
	if err := s.Insert(context.Background(), Event{ID: "l" + strconv.Itoa(n), OccurredAt: at, ReceivedAt: at,
		InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_SUCCEEDED", Principal: principal,
		ClientHost: &host, Success: true, Severity: "info", SessionID: "s", SequenceNo: uint64(n), Raw: "{}"}); err != nil {
		t.Fatal(err)
	}
}

func firstSeenRule(t *testing.T, s *Store) AlarmRule {
	t.Helper()
	yes := true
	r, err := s.CreateRule(context.Background(), AlarmRule{Name: "n", Filter: AlarmFilter{Category: "login", Success: &yes},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600,
		FirstSeen: &AlarmFirstSeen{LearningDays: 1}}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	return r
}

func alerts(t *testing.T, s *Store, r AlarmRule, at time.Time) int {
	t.Helper()
	ctx := context.Background()
	if err := s.LearnFirstSeen(ctx, r, at.Add(-time.Hour), at); err != nil {
		t.Fatal(err)
	}
	groups, err := s.CountGroups(ctx, r, at.Add(-time.Hour), at)
	if err != nil {
		t.Fatal(err)
	}
	return len(groups)
}

// What was learnt outlives the events, a restart and a backup copy.
func TestFirstSeenSurvivesRetentionRestartAndBackup(t *testing.T) {
	dir := t.TempDir()
	s, err := Open(filepath.Join(dir, "a.db"))
	if err != nil {
		t.Fatal(err)
	}
	start := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	login(t, s, 1, "alice", start.Add(-time.Hour))
	r := firstSeenRule(t, s)
	if n := alerts(t, s, r, start); n != 0 {
		t.Fatalf("alerts on activation = %d", n)
	}
	if _, err := s.db.Exec(`DELETE FROM audit_events`); err != nil { // as retention does
		t.Fatal(err)
	}
	copyPath := filepath.Join(dir, "copy.db")
	if err := s.SnapshotTo(copyPath); err != nil {
		t.Fatal(err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	later := start.Add(100 * 24 * time.Hour)
	for n, path := range []string{filepath.Join(dir, "a.db"), copyPath} {
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		login(t, s, 10+n, "alice", later.Add(-time.Minute))
		if got := alerts(t, s, r, later); got != 0 {
			t.Errorf("%s: known pair alerted %d", path, got)
		}
		login(t, s, 20+n, "mallory", later.Add(-time.Minute))
		if got := alerts(t, s, r, later); got != 1 {
			t.Errorf("%s: new pair alerts = %d, want 1", path, got)
		}
		_ = s.Close()
	}
}

// The memory of a rule is bounded: the pairs not seen for longest are dropped,
// and stored events still keep them from looking new.
func TestFirstSeenIsBounded(t *testing.T) {
	defer func(n int) { maxFirstSeenPairs = n }(maxFirstSeenPairs)
	maxFirstSeenPairs = 2
	s := openPerfStore(t)
	start := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	login(t, s, 1, "a", start.Add(-72*time.Hour))
	login(t, s, 2, "b", start.Add(-48*time.Hour))
	login(t, s, 3, "c", start.Add(-24*time.Hour))
	r := firstSeenRule(t, s)
	pairs := func() (n int) {
		if err := s.db.QueryRow(`SELECT COUNT(*) FROM alarm_first_seen WHERE rule_id = ?`, r.ID).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	alerts(t, s, r, start)
	if n := pairs(); n != 2 {
		t.Fatalf("pairs after activation = %d, want 2", n)
	}
	later := start.Add(48 * time.Hour)
	login(t, s, 4, "a", later.Add(-time.Minute)) // dropped, but stored
	if n := alerts(t, s, r, later); n != 0 || pairs() != 2 {
		t.Fatalf("alerts = %d pairs = %d, want 0 and 2", n, pairs())
	}
	if err := s.DeleteRule(context.Background(), r.ID); err != nil {
		t.Fatal(err)
	}
	var left int
	if err := s.db.QueryRow(`SELECT (SELECT COUNT(*) FROM alarm_first_seen) + (SELECT COUNT(*) FROM alarm_first_seen_state)`).Scan(&left); err != nil || left != 0 {
		t.Fatalf("left after delete = %d, %v", left, err)
	}
}

// A preview of a first-seen rule reads the stored events and writes nothing.
func TestFirstSeenPreviewWritesNothing(t *testing.T) {
	s := openPerfStore(t)
	ctx := context.Background()
	start := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	login(t, s, 1, "a", start.Add(-72*time.Hour))
	login(t, s, 2, "a", start.Add(-time.Minute))
	login(t, s, 3, "b", start.Add(-2*time.Minute))
	login(t, s, 4, "b", start.Add(-time.Minute))
	login(t, s, 5, "c", start.Add(-71*time.Hour)) // inside the learning day
	r := firstSeenRule(t, s)
	var before, after int64
	if err := s.db.QueryRow(`SELECT total_changes()`).Scan(&before); err != nil {
		t.Fatal(err)
	}
	p, err := s.PreviewAlarmRule(ctx, r, "all", start)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.db.QueryRow(`SELECT total_changes()`).Scan(&after); err != nil {
		t.Fatal(err)
	}
	var rows int
	if err := s.db.QueryRow(`SELECT (SELECT COUNT(*) FROM alarm_first_seen) + (SELECT COUNT(*) FROM alarm_first_seen_state)`).Scan(&rows); err != nil {
		t.Fatal(err)
	}
	if p.Matched != 1 || p.BreachingGroups != 1 || rows != 0 || after != before {
		t.Fatalf("preview = %+v, memory rows = %d, changes = %d", p, rows, after-before)
	}
}

// The queries of the first-seen and row-count conditions read a bounded range,
// one principal or the index of events with rows: never the whole table.
func TestFirstSeenAndRowsQueryPlans(t *testing.T) {
	s := openPerfStore(t)
	ctx := context.Background()
	to := time.Date(2026, 2, 2, 12, 0, 0, 0, time.UTC)
	from := to.Add(-time.Hour)
	r := firstSeenRule(t, s)
	check := func(name, query string, args []any, want string) {
		t.Helper()
		plan := queryPlan(t, s, query, args...)
		t.Logf("%s: %s", name, plan)
		if !strings.Contains(plan, want) || strings.Contains(plan, "SCAN audit_events") {
			t.Errorf("%s plan = %q, want %q", name, plan, want)
		}
	}
	check("earlier login", firstSeenEarlierSQL(r), firstSeenEarlierArgs(r, "a", "h", to.Format(timeLayout)),
		principalIndex+" (<expr>=? AND occurred_at<?)")
	rows := 10
	for name, rule := range map[string]AlarmRule{"first seen": r,
		"rows": {Filter: r.Filter, GroupBy: r.GroupBy, RowsOver: &rows}} {
		conds, args, err := s.ruleConditions(ctx, rule, from, to)
		if err != nil {
			t.Fatal(err)
		}
		want := "idx_audit_events_category_occurred (category=? AND occurred_at>? AND occurred_at<?)"
		if name == "rows" {
			want = "idx_audit_events_rows (occurred_at>? AND occurred_at<?)"
		}
		check(name, "SELECT principal, COUNT(*) FROM audit_events WHERE "+strings.Join(conds, " AND ")+" GROUP BY principal", args, want)
	}
	check("instance rows", `SELECT id FROM instances WHERE EXISTS (SELECT 1 FROM audit_events
		INDEXED BY idx_audit_events_rows_instance WHERE instance_id = instances.id AND `+eventRowsSQL+` > 0)`,
		nil, "idx_audit_events_rows_instance (instance_id=?)")
}
