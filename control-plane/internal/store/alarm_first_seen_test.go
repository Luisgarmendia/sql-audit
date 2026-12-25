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

// Tables of a login that kept the pair after the rule is edited (newhost).
func TestFirstSeenPairsKeptOnUpdate(t *testing.T) {
	s := openPerfStore(t)
	ctx := context.Background()
	start := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	login(t, s, 1, "alice", start.Add(-72*time.Hour))
	r := firstSeenRule(t, s)
	if n := alerts(t, s, r, start); n != 0 {
		t.Fatalf("alerts on activation = %d", n)
	}
	pairs := func() (n int) {
		if err := s.db.QueryRow(`SELECT COUNT(*) FROM alarm_first_seen WHERE rule_id = ?`, r.ID).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	before := pairs()
	if before == 0 {
		t.Fatal("no learnt pairs to keep")
	}
	r.Name = "edited"
	r.Enabled = true
	if _, err := s.UpdateRule(ctx, r); err != nil {
		t.Fatal(err)
	}
	if after := pairs(); after != before {
		t.Fatalf("pairs after update = %d, want %d", after, before)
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
	check("activation step bound", `SELECT occurred_at FROM audit_events
		WHERE occurred_at >= ? AND occurred_at < ? ORDER BY occurred_at LIMIT 1 OFFSET ?`,
		[]any{from.Format(timeLayout), to.Format(timeLayout), firstSeenBatch}, "USING COVERING INDEX idx_audit_events_occurred (occurred_at>? AND occurred_at<?)")
	check("instance rows", `SELECT id FROM instances WHERE EXISTS (SELECT 1 FROM audit_events
		INDEXED BY idx_audit_events_rows_instance WHERE instance_id = instances.id AND `+eventRowsSQL+` > 0)`,
		nil, "idx_audit_events_rows_instance (instance_id=?)")
}

// Activation reads the history in short steps: events are stored between them,
// a restart resumes where it stopped, and nothing alerts until it is done.
func TestFirstSeenActivationInSteps(t *testing.T) {
	defer func(n int, d time.Duration) { firstSeenBatch, firstSeenBudget = n, d }(firstSeenBatch, firstSeenBudget)
	firstSeenBatch, firstSeenBudget = 2, 0 // one step of two events per call
	path := filepath.Join(t.TempDir(), "s.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	start := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	for i := range 6 {
		login(t, s, i+1, "p"+strconv.Itoa(i), start.Add(time.Duration(i-10)*time.Hour))
	}
	// more events at one instant than a step reads
	for i := range 5 {
		login(t, s, 7+i, "same"+strconv.Itoa(i), start.Add(-time.Hour))
	}
	r := firstSeenRule(t, s)
	count := func(query string) (n int) {
		if err := s.db.QueryRow(query, r.ID).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	complete := func() bool {
		return count(`SELECT COUNT(*) FROM alarm_first_seen_state WHERE rule_id = ? AND next_at IS NULL`) == 1
	}
	pairs := func() int { return count(`SELECT COUNT(*) FROM alarm_first_seen WHERE rule_id = ?`) }

	if n := alerts(t, s, r, start); n != 0 || complete() || pairs() != 2 {
		t.Fatalf("after one step: alerts = %d complete = %v pairs = %d", n, complete(), pairs())
	}
	// past the learning period, a new pair, while still incomplete
	later := start.Add(72 * time.Hour)
	login(t, s, 100, "mallory", later.Add(-time.Minute)) // ingest between steps
	if n := alerts(t, s, r, later); n != 0 || complete() || pairs() != 4 {
		t.Fatalf("after two steps: alerts = %d complete = %v pairs = %d", n, complete(), pairs())
	}
	if err := s.Close(); err != nil { // restart
		t.Fatal(err)
	}
	if s, err = Open(path); err != nil {
		t.Fatal(err)
	}
	for i := 0; !complete(); i++ {
		if i > 20 {
			t.Fatal("activation does not finish")
		}
		if n := alerts(t, s, r, later); n != 0 && !complete() {
			t.Fatalf("alerted %d while learning", n)
		}
	}
	if n := alerts(t, s, r, later); n != 1 {
		t.Fatalf("alerts once complete = %d, want 1 (mallory)", n)
	}
	if pairs() != 12 {
		t.Fatalf("pairs = %d, want the 11 stored and mallory", pairs())
	}
	// every stored pair was learnt, including those sharing one instant
	for i := range 5 {
		login(t, s, 200+i, "same"+strconv.Itoa(i), later.Add(-time.Second))
	}
	if n := alerts(t, s, r, later); n != 1 {
		t.Fatalf("known pairs alerted: groups = %d, want only mallory", n)
	}
}
