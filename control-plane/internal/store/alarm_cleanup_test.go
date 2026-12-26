package store

import (
	"context"
	"strconv"
	"strings"
	"testing"
	"time"
)

// Coverage goes once its event is gone or too old for any window, a step at a
// time; what a later incident would otherwise list stays.
func TestPruneCoveredEvents(t *testing.T) {
	s := openPerfStore(t)
	ctx := context.Background()
	now := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	schedule := WorkingHours()
	r, err := s.CreateRule(ctx, AlarmRule{Name: "n", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600,
		OutsideSchedule: &schedule}, now)
	if err != nil {
		t.Fatal(err)
	}
	incident := func(opened time.Time, group ...string) string {
		t.Helper()
		key := `{"principal":"a` + strconv.Itoa(int(opened.Unix())) + `"}`
		if len(group) > 0 {
			key = group[0]
		}
		inc, err := s.OpenIncident(ctx, r.ID, key, 1, opened, opened)
		if err != nil {
			t.Fatal(err)
		}
		if err := s.ResolveIncidentBy(ctx, inc.ID, "ana", opened.Add(time.Minute)); err != nil {
			t.Fatal(err)
		}
		return inc.ID
	}
	n := 0
	cover := func(incidentID string, at time.Time, stored bool) {
		t.Helper()
		n++
		id := "e" + strconv.Itoa(n)
		if stored {
			if err := s.Insert(ctx, Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i", Engine: "sql_server",
				Category: "permission", Action: "GRANT", Principal: "a", Success: true, Severity: "info", SessionID: "s",
				SequenceNo: uint64(n), Raw: "{}"}); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := s.db.Exec(`INSERT INTO alarm_incident_events (incident_id, event_id) VALUES (?, ?)`, incidentID, id); err != nil {
			t.Fatal(err)
		}
	}
	old := now.Add(-20 * 24 * time.Hour)
	alone := incident(old)
	cover(alone, old, true)                                         // e1 too old
	cover(alone, now.Add(-time.Hour), false)                        // e2 gone
	cover(incident(now.Add(-time.Hour)), now.Add(-time.Hour), true) // e3 recent
	// e4 is old, but the next incident's range holds it
	first := incident(old.Add(48*time.Hour), "g")
	cover(first, old.Add(48*time.Hour), true)
	incident(old.Add(48*time.Hour+30*time.Minute), "g")
	cover(alone, old, true) // e5 too old

	left := func() (out []string) {
		rows, err := s.db.Query(`SELECT event_id FROM alarm_incident_events ORDER BY event_id`)
		if err != nil {
			t.Fatal(err)
		}
		defer rows.Close()
		for rows.Next() {
			var id string
			if err := rows.Scan(&id); err != nil {
				t.Fatal(err)
			}
			out = append(out, id)
		}
		return out
	}
	var at CoverageCursor
	steps := 0
	for {
		before := len(left())
		if at, err = s.PruneCoveredEvents(ctx, at, 2, now); err != nil {
			t.Fatal(err)
		}
		if got := before - len(left()); got > 2 {
			t.Fatalf("one step removed %d rows", got)
		}
		steps++
		if at == (CoverageCursor{}) || steps > 10 {
			break
		}
	}
	if got := left(); len(got) != 2 || got[0] != "e3" || got[1] != "e4" || steps != 3 {
		t.Fatalf("left = %v after %d steps, want e3 and e4 after 3", got, steps)
	}
}

// A plain rule keeps its coverage while an event could still fall in any
// window (at most 7 days) and loses it only after that.
func TestPruneCoveredEventsPlainRule(t *testing.T) {
	s := openPerfStore(t)
	ctx := context.Background()
	now := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "plain", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 600, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, `{"principal":"a"}`, 1, now, now)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.ResolveIncidentBy(ctx, inc.ID, "ana", now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	add := func(id string, seq uint64, at time.Time) {
		t.Helper()
		if err := s.Insert(ctx, Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i", Engine: "sql_server",
			Category: "login", Action: "LOGIN_FAILED", Principal: "a", Success: false, Severity: "info",
			SessionID: "s", SequenceNo: seq, Raw: "{}"}); err != nil {
			t.Fatal(err)
		}
		if _, err := s.db.Exec(`INSERT INTO alarm_incident_events (incident_id, event_id) VALUES (?, ?)`, inc.ID, id); err != nil {
			t.Fatal(err)
		}
	}
	add("old", 1, now.Add(-8*24*time.Hour))
	add("recent", 2, now.Add(-time.Hour))
	if _, err := s.PruneCoveredEvents(ctx, CoverageCursor{}, 100, now); err != nil {
		t.Fatal(err)
	}
	rows, err := s.db.Query(`SELECT event_id FROM alarm_incident_events ORDER BY event_id`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var left []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			t.Fatal(err)
		}
		left = append(left, id)
	}
	if len(left) != 1 || left[0] != "recent" {
		t.Fatalf("left = %v, want only recent", left)
	}
}

// The case-folded lookup of a folding rule's newest incident spelling searches
// the expression index matching its query.
func TestKeepIncidentSpellingUsesExpressionIndex(t *testing.T) {
	s := openPerfStore(t)
	plan := queryPlan(t, s, `SELECT group_key FROM alarm_incidents
		WHERE rule_id = ? AND lower(group_key) = lower(?) ORDER BY opened_at DESC, id LIMIT 1`,
		"r1", `{"principal":"Alice"}`)
	t.Logf("plan: %s", plan)
	if !strings.Contains(plan, "idx_alarm_incidents_rule_lower_group") {
		t.Fatalf("plan = %q, want expression index idx_alarm_incidents_rule_lower_group", plan)
	}
}

func TestReportBruteForceIgnoresCase(t *testing.T) {
	s := openPerfStore(t)
	t0 := time.Date(2026, 2, 2, 10, 0, 0, 0, time.UTC)
	for i, c := range []struct {
		principal, host, action string
		ok                      bool
	}{{"Admin", "H", "LOGIN_FAILED", false}, {"admin", "h", "LOGIN_SUCCEEDED", true}, {"ADMIN", "h", "LOGIN_SUCCEEDED", true}} {
		host := c.host
		at := t0.Add(time.Duration(i) * time.Minute)
		if err := s.Insert(context.Background(), Event{ID: "c" + strconv.Itoa(i), OccurredAt: at, ReceivedAt: at, InstanceID: "i",
			Engine: "sql_server", Category: "login", Action: c.action, Principal: c.principal, ClientHost: &host, Success: c.ok,
			Severity: "info", SessionID: "s", SequenceNo: uint64(i + 1), Raw: "{}"}); err != nil {
			t.Fatal(err)
		}
	}
	rep, err := s.ReportRisk(context.Background(), ReportRiskParams{Preset: "brute_force_success", From: t0, To: t0.Add(time.Hour)})
	if err != nil || rep.Total != 1 || len(rep.Rows) != 1 || rep.Rows[0].EventID != "c1" || rep.Rows[0].Principal != "admin" {
		t.Fatalf("report = %+v, %v", rep.Rows, err)
	}
}
