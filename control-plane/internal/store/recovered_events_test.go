package store

import (
	"context"
	"fmt"
	"testing"
	"time"
)

func recoveredTestEvent(id string, seq uint64, at time.Time, category, action, principal, host string, ok, recovered bool) Event {
	var h *string
	if host != "" {
		hostCopy := host
		h = &hostCopy
	}
	return Event{
		ID: id, OccurredAt: at, ReceivedAt: at.Add(time.Minute), InstanceID: "i1",
		Engine: "sql_server", Category: category, Action: action, Principal: principal,
		ClientHost: h, Success: ok, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
		Recovered: recovered,
	}
}

func insertRecoveredTestEvent(t *testing.T, s *Store, e Event) {
	t.Helper()
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatalf("insert %s: %v", e.ID, err)
	}
}

func TestRecoveredEventsExcludedFromPlainRuleMatching(t *testing.T) {
	ctx := context.Background()
	at := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	s := openPerfStore(t)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "plain",
		Filter:  AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 2, WindowSeconds: 3600}, at)
	if err != nil {
		t.Fatal(err)
	}

	// Recovered-only rows never match the rule.
	insertRecoveredTestEvent(t, s, recoveredTestEvent("rec-1", 1, at.Add(-3*time.Minute),
		"login", "LOGIN_FAILED", "alice", "h", false, true))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("rec-2", 2, at.Add(-2*time.Minute),
		"login", "LOGIN_FAILED", "alice", "h", false, true))
	if groups, err := s.CountGroups(ctx, r, at.Add(-time.Hour), at); err != nil || len(groups) != 0 {
		t.Fatalf("recovered-only groups = %+v, err %v; want none", groups, err)
	}

	// A mixed set counts only the normal row.
	insertRecoveredTestEvent(t, s, recoveredTestEvent("norm-1", 3, at.Add(-90*time.Second),
		"login", "LOGIN_FAILED", "alice", "h", false, false))
	groups, err := s.CountGroupsFrom(ctx, r, at.Add(-time.Hour), at, 1)
	if err != nil || len(groups) != 1 || groups[0].Count != 1 {
		t.Fatalf("mixed group = %+v, err %v; want one group with count 1", groups, err)
	}
	insertRecoveredTestEvent(t, s, recoveredTestEvent("norm-2", 4, at.Add(-time.Minute),
		"login", "LOGIN_FAILED", "alice", "h", false, false))
	groups, err = s.CountGroups(ctx, r, at.Add(-time.Hour), at)
	if err != nil || len(groups) != 1 || groups[0].Count != 2 {
		t.Fatalf("mixed threshold group = %+v, err %v; want one group with count 2", groups, err)
	}

	// Recovered rows stay visible in event reads.
	events, total, err := s.QueryEvents(ctx, EventFilter{From: at.Add(-time.Hour), To: at})
	if err != nil || total != 4 || len(events) != 4 {
		t.Fatalf("events total=%d len=%d err=%v; want 4", total, len(events), err)
	}
	ids := map[string]bool{}
	for _, e := range events {
		ids[e.ID] = true
	}
	for _, id := range []string{"rec-1", "rec-2", "norm-1", "norm-2"} {
		if !ids[id] {
			t.Errorf("event listing missing %s", id)
		}
	}
}

func TestRecoveredEventsExcludedFromAfterFailures(t *testing.T) {
	ctx := context.Background()
	at := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	s := openPerfStore(t)
	yes := true
	r, err := s.CreateRule(ctx, AlarmRule{Name: "bfok",
		Filter:  AlarmFilter{Category: "login", Action: "LOGIN_SUCCEEDED", Success: &yes},
		GroupBy: []string{"principal", "client_host"}, Threshold: 1, WindowSeconds: 3600,
		AfterFailures: &AlarmFailures{Count: 2, WindowSeconds: 300}}, at)
	if err != nil {
		t.Fatal(err)
	}

	// Recovered failures do not build up to the threshold.
	insertRecoveredTestEvent(t, s, recoveredTestEvent("rf-1", 1, at.Add(-120*time.Second),
		"login", "LOGIN_FAILED", "alice", "h", false, true))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("rf-2", 2, at.Add(-119*time.Second),
		"login", "LOGIN_FAILED", "alice", "h", false, true))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("ns-1", 3, at.Add(-60*time.Second),
		"login", "LOGIN_SUCCEEDED", "alice", "h", true, false))

	// A recovered success does not count as the login after failures.
	insertRecoveredTestEvent(t, s, recoveredTestEvent("nf-1", 4, at.Add(-120*time.Second),
		"login", "LOGIN_FAILED", "bob", "h", false, false))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("nf-2", 5, at.Add(-119*time.Second),
		"login", "LOGIN_FAILED", "bob", "h", false, false))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("rs-1", 6, at.Add(-60*time.Second),
		"login", "LOGIN_SUCCEEDED", "bob", "h", true, true))

	// Mixed normal and recovered failures: one normal failure is not enough.
	insertRecoveredTestEvent(t, s, recoveredTestEvent("cf-n", 7, at.Add(-110*time.Second),
		"login", "LOGIN_FAILED", "carol", "h", false, false))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("cf-r1", 8, at.Add(-108*time.Second),
		"login", "LOGIN_FAILED", "carol", "h", false, true))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("cf-r2", 9, at.Add(-107*time.Second),
		"login", "LOGIN_FAILED", "carol", "h", false, true))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("cs", 10, at.Add(-50*time.Second),
		"login", "LOGIN_SUCCEEDED", "carol", "h", true, false))

	if groups, err := s.CountGroups(ctx, r, at.Add(-time.Hour), at); err != nil || len(groups) != 0 {
		t.Fatalf("recovered/mixed groups = %+v, err %v; want none", groups, err)
	}

	// The second normal failure reaches the threshold.
	insertRecoveredTestEvent(t, s, recoveredTestEvent("cf-n2", 11, at.Add(-106*time.Second),
		"login", "LOGIN_FAILED", "carol", "h", false, false))
	groups, err := s.CountGroups(ctx, r, at.Add(-time.Hour), at)
	if err != nil || len(groups) != 1 || groups[0].Count != 1 {
		t.Fatalf("threshold group = %+v, err %v; want one group (carol)", groups, err)
	}
}

func TestRecoveredEventsExcludedFromFirstSeenLearning(t *testing.T) {
	ctx := context.Background()
	start := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	yes := true
	newRule := func(t *testing.T, s *Store) AlarmRule {
		t.Helper()
		r, err := s.CreateRule(ctx, AlarmRule{Name: "newhost",
			Filter:  AlarmFilter{Category: "login", Action: "LOGIN_SUCCEEDED", Success: &yes},
			GroupBy: []string{"principal", "client_host"}, Threshold: 1, WindowSeconds: 3600,
			FirstSeen: &AlarmFirstSeen{LearningDays: 1}}, start)
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	pairs := func(t *testing.T, s *Store, ruleID string) []string {
		t.Helper()
		rows, err := s.db.Query(`SELECT principal FROM alarm_first_seen WHERE rule_id = ? ORDER BY principal`, ruleID)
		if err != nil {
			t.Fatal(err)
		}
		defer rows.Close()
		var out []string
		for rows.Next() {
			var p string
			if err := rows.Scan(&p); err != nil {
				t.Fatal(err)
			}
			out = append(out, p)
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
		return out
	}

	t.Run("recovered only", func(t *testing.T) {
		s := openPerfStore(t)
		insertRecoveredTestEvent(t, s, recoveredTestEvent("rl-1", 1, start.Add(-48*time.Hour),
			"login", "LOGIN_SUCCEEDED", "alice", "h", true, true))
		r := newRule(t, s)
		if err := s.LearnFirstSeen(ctx, r, start.Add(-time.Hour), start); err != nil {
			t.Fatal(err)
		}
		if got := pairs(t, s, r.ID); len(got) != 0 {
			t.Fatalf("pairs learnt from recovered only = %v, want none", got)
		}
		laterFrom, laterTo := start.Add(48*time.Hour-time.Hour), start.Add(48*time.Hour+time.Minute)
		insertRecoveredTestEvent(t, s, recoveredTestEvent("nl-1", 2, start.Add(48*time.Hour),
			"login", "LOGIN_SUCCEEDED", "alice", "h", true, false))
		if err := s.LearnFirstSeen(ctx, r, laterFrom, laterTo); err != nil {
			t.Fatal(err)
		}
		groups, err := s.CountGroups(ctx, r, laterFrom, laterTo)
		if err != nil || len(groups) != 1 {
			t.Fatalf("groups after normal login = %+v, err %v; want one (alice)", groups, err)
		}
	})

	t.Run("mixed normal and recovered", func(t *testing.T) {
		s := openPerfStore(t)
		insertRecoveredTestEvent(t, s, recoveredTestEvent("rl-2", 1, start.Add(-48*time.Hour),
			"login", "LOGIN_SUCCEEDED", "alice", "h", true, true))
		insertRecoveredTestEvent(t, s, recoveredTestEvent("nl-2", 2, start.Add(-48*time.Hour),
			"login", "LOGIN_SUCCEEDED", "bob", "h", true, false))
		r := newRule(t, s)
		if err := s.LearnFirstSeen(ctx, r, start.Add(-time.Hour), start); err != nil {
			t.Fatal(err)
		}
		if got := pairs(t, s, r.ID); fmt.Sprint(got) != "[bob]" {
			t.Fatalf("learnt pairs = %v, want [bob]", got)
		}
		laterFrom, laterTo := start.Add(48*time.Hour-time.Hour), start.Add(48*time.Hour+time.Minute)
		insertRecoveredTestEvent(t, s, recoveredTestEvent("nl-3", 3, start.Add(48*time.Hour),
			"login", "LOGIN_SUCCEEDED", "alice", "h", true, false))
		insertRecoveredTestEvent(t, s, recoveredTestEvent("nl-4", 4, start.Add(48*time.Hour),
			"login", "LOGIN_SUCCEEDED", "bob", "h", true, false))
		if err := s.LearnFirstSeen(ctx, r, laterFrom, laterTo); err != nil {
			t.Fatal(err)
		}
		groups, err := s.CountGroups(ctx, r, laterFrom, laterTo)
		if err != nil || len(groups) != 1 {
			t.Fatalf("groups after normal logins = %+v, err %v; want one (alice)", groups, err)
		}
		if groups[0].Key != `{"principal":"alice","client_host":"h"}` {
			t.Fatalf("alerting group = %s, want alice", groups[0].Key)
		}
	})
}

func TestRecoveredEventsNotCoveredByIncidents(t *testing.T) {
	ctx := context.Background()
	at := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	s := openPerfStore(t)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "plain",
		Filter:  AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600}, at)
	if err != nil {
		t.Fatal(err)
	}
	insertRecoveredTestEvent(t, s, recoveredTestEvent("cover-rec", 1, at.Add(-2*time.Minute),
		"login", "LOGIN_FAILED", "alice", "h", false, true))
	insertRecoveredTestEvent(t, s, recoveredTestEvent("cover-norm", 2, at.Add(-time.Minute),
		"login", "LOGIN_FAILED", "alice", "h", false, false))
	key := `{"principal":"alice"}`
	inc, err := s.OpenIncident(ctx, r.ID, key, 1, at, at.Add(-time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if err := s.CoverIncident(ctx, r, inc.ID, key, at.Add(-time.Hour), at); err != nil {
		t.Fatal(err)
	}
	rows, err := s.db.Query(`SELECT event_id FROM alarm_incident_events WHERE incident_id = ? ORDER BY event_id`, inc.ID)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var covered []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			t.Fatal(err)
		}
		covered = append(covered, id)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if fmt.Sprint(covered) != "[cover-norm]" {
		t.Fatalf("covered events = %v, want [cover-norm]", covered)
	}
}

func TestRecoveredEventsVisibleInEventAndEvidenceQueries(t *testing.T) {
	ctx := context.Background()
	at := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	s := openPerfStore(t)
	normal := recoveredTestEvent("vis-normal", 1, at.Add(-2*time.Minute),
		"login", "LOGIN_SUCCEEDED", "alice", "h", true, false)
	recovered := recoveredTestEvent("vis-rec", 2, at.Add(-time.Minute),
		"login", "LOGIN_SUCCEEDED", "bob", "h", true, true)
	accepted, dup, rej, err := s.InsertBatch(ctx, []Event{normal, recovered})
	if err != nil || accepted != 2 || dup != 0 || rej != 0 {
		t.Fatalf("insert batch = %d/%d/%d, %v; want 2/0/0 nil", accepted, dup, rej, err)
	}
	filter := EventFilter{From: at.Add(-time.Hour), To: at}
	events, total, err := s.QueryEvents(ctx, filter)
	if err != nil || total != 2 || len(events) != 2 {
		t.Fatalf("event listing total=%d len=%d err=%v; want 2", total, len(events), err)
	}
	ids := map[string]bool{}
	for _, e := range events {
		ids[e.ID] = true
	}
	if !ids["vis-normal"] || !ids["vis-rec"] {
		t.Fatalf("event listing ids = %v, want vis-normal and vis-rec", ids)
	}
	evidence, err := s.QueryEventsForEvidence(ctx, filter)
	if err != nil || len(evidence) != 2 {
		t.Fatalf("evidence events = %d, err %v; want 2", len(evidence), err)
	}
	for _, e := range evidence {
		if e.ID != "vis-normal" && e.ID != "vis-rec" {
			t.Fatalf("unexpected evidence event %s", e.ID)
		}
	}
}
