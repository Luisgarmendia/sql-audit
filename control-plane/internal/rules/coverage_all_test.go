package rules

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// incidentTimesAndTotal lists the incident's related events oldest first and
// the breakdown total, so the detail and breakdown can be compared with the
// incident.
func incidentTimesAndTotal(t *testing.T, f *fixture, r store.AlarmRule, inc store.Incident, now time.Time) ([]time.Time, int) {
	t.Helper()
	ctx := context.Background()
	from, to := store.IncidentRange(inc, r, now)
	evs, total, err := f.s.IncidentEvents(ctx, store.IncidentScope{
		Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey, From: from, To: to,
	}, 100, 0)
	if err != nil {
		t.Fatal(err)
	}
	breakdown, err := f.s.IncidentBreakdown(ctx, store.IncidentScope{
		Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey, From: from, To: to,
	})
	if err != nil {
		t.Fatal(err)
	}
	if total != len(evs) || breakdown.Total != total || inc.EventCount != total {
		t.Fatalf("counts disagree: incident %d, events total %d (%d loaded), breakdown %d",
			inc.EventCount, total, len(evs), breakdown.Total)
	}
	times := make([]time.Time, 0, len(evs))
	for _, e := range evs {
		times = append(times, e.OccurredAt.UTC())
	}
	slices.SortFunc(times, func(a, b time.Time) int { return a.Compare(b) })
	return times, total
}

// Every rule, with or without a condition, covers the events of a resolved
// incident: one new event opens nothing and a full new batch opens a new
// incident that lists only the new events.
func TestPlainRuleIncidentCoverage(t *testing.T) {
	m := func(n int) time.Time { return now.Add(time.Duration(n) * time.Minute) }

	t.Run("one new event after resolve opens nothing", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.ruleWithWindow(600, 3), &recorder{}
		f.failures("alice", "i1", 3, m(-1))
		f.tick(rec, m(0))
		old := f.incidents(r)
		if len(old) != 1 || old[0].EventCount != 3 || rec.count() != 1 {
			t.Fatalf("initial = %+v notifications = %d", old, rec.count())
		}
		f.resolveActive(r, m(0).Add(time.Second))
		f.failures("alice", "i1", 1, m(1))
		f.tick(rec, m(2))
		f.expect(r, rec, 1, 1, "one new event")
		got := f.incidents(r)[0]
		if got.Status != store.IncidentResolved || got.EventCount != 3 || !got.LastEventAt.Equal(old[0].LastEventAt) {
			t.Fatalf("resolved incident changed: %+v", got)
		}
	})

	t.Run("three new events open a new incident with only them", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.ruleWithWindow(600, 3), &recorder{}
		f.failures("alice", "i1", 3, m(-1))
		f.tick(rec, m(0))
		f.resolveActive(r, m(0).Add(time.Second))
		f.failures("alice", "i1", 2, m(1))
		f.tick(rec, m(2))
		f.expect(r, rec, 1, 1, "two new events")
		f.failures("alice", "i1", 1, m(3))
		f.tick(rec, m(4))
		f.expect(r, rec, 2, 2, "three new events")
		incs := f.incidents(r) // newest first
		newInc, oldInc := incs[0], incs[1]
		if newInc.EventCount != 3 || rec.ns[1].EventCount != 3 {
			t.Fatalf("new incident event_count = %d, notification = %d, want 3", newInc.EventCount, rec.ns[1].EventCount)
		}
		if strings.Contains(rec.ns[1].Subject, "sigue ocurriendo") {
			t.Fatalf("new incident notified as continuing: %q", rec.ns[1].Subject)
		}
		wantNew := []time.Time{m(1).Add(-time.Second), m(1), m(3)}
		slices.SortFunc(wantNew, func(a, b time.Time) int { return a.Compare(b) })
		if got, _ := incidentTimesAndTotal(t, f, r, newInc, m(4)); !gotEqual(got, wantNew) {
			t.Errorf("new incident lists %v, want only %v", got, wantNew)
		}
		wantOld := []time.Time{m(-1).Add(-2 * time.Second), m(-1).Add(-time.Second), m(-1)}
		if got, _ := incidentTimesAndTotal(t, f, r, oldInc, m(4)); !gotEqual(got, wantOld) {
			t.Errorf("resolved incident lists %v, want only %v", got, wantOld)
		}
	})

	t.Run("a late event older than the covered ones still counts", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.ruleWithWindow(600, 3), &recorder{}
		f.failures("alice", "i1", 3, m(-1))
		f.tick(rec, m(0))
		f.resolveActive(r, m(0).Add(time.Second))
		f.failures("alice", "i1", 1, m(-5))
		f.tick(rec, m(1))
		f.expect(r, rec, 1, 1, "one late event")
		f.failures("alice", "i1", 2, m(2))
		f.tick(rec, m(3))
		f.expect(r, rec, 2, 2, "late event plus a new batch")
		newInc := f.incidents(r)[0]
		want := []time.Time{m(-5), m(2).Add(-time.Second), m(2)}
		slices.SortFunc(want, func(a, b time.Time) int { return a.Compare(b) })
		if got, _ := incidentTimesAndTotal(t, f, r, newInc, m(3)); !gotEqual(got, want) {
			t.Errorf("new incident lists %v, want late plus new %v", got, want)
		}
	})
}

func gotEqual(a, b []time.Time) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if !a[i].Equal(b[i]) {
			return false
		}
	}
	return true
}

// cleared_at marks the first evaluation where a resolved incident's group has
// no uncovered matching event; it is not needed to decide a later incident.
func TestClearedMarkSemantics(t *testing.T) {
	m := func(n int) time.Time { return now.Add(time.Duration(n) * time.Minute) }

	t.Run("resolved incident clears once its uncovered events leave", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.ruleWithWindow(600, 3), &recorder{}
		f.failures("alice", "i1", 3, m(-1))
		f.tick(rec, m(0))
		f.resolveActive(r, m(0).Add(time.Second))
		f.failures("alice", "i1", 1, m(1))
		f.tick(rec, m(2))
		got := f.incidents(r)[0]
		if got.ClearedAt != nil {
			t.Fatalf("cleared_at = %v while an uncovered event is in the window", got.ClearedAt)
		}
		f.tick(rec, m(15))
		got = f.incidents(r)[0]
		if got.ClearedAt == nil || !got.ClearedAt.Equal(m(15)) {
			t.Fatalf("cleared_at = %v, want %v", got.ClearedAt, m(15))
		}
		f.expect(r, rec, 1, 1, "cleared")
	})

	t.Run("quiet auto-resolve records the clear", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.ruleWithWindow(600, 3), &recorder{}
		f.failures("alice", "i1", 3, m(-1))
		f.tick(rec, m(0))
		f.tick(rec, m(15))
		got := f.incidents(r)[0]
		if got.Status != store.IncidentResolved || got.ClearedAt == nil || !got.ClearedAt.Equal(m(15)) {
			t.Fatalf("auto-resolved incident = %+v", got)
		}
		f.expect(r, rec, 1, 1, "auto-resolved")
	})
}

// A resolved rule without a condition never continues the old incident or
// sends the old 24 h "sigue ocurriendo" escalation.
func TestPlainRuleNeverEscalates(t *testing.T) {
	m := func(n int) time.Time { return now.Add(time.Duration(n) * time.Minute) }
	f := newFixture(t)
	r, rec := f.ruleWithWindow(2*86400, 3), &recorder{}
	f.failures("alice", "i1", 3, m(-1))
	f.tick(rec, m(0))
	f.resolveActive(r, m(0).Add(time.Second))
	f.failures("alice", "i1", 1, m(2))
	f.tick(rec, m(2))
	f.tick(rec, m(25*60))
	f.expect(r, rec, 1, 1, "no escalation")
	got := f.incidents(r)[0]
	if got.EscalatedAt != nil || got.EventCount != 3 {
		t.Fatalf("resolved incident changed or escalated: %+v", got)
	}
	if strings.Contains(rec.ns[0].Subject, "sigue ocurriendo") {
		t.Fatalf("notification subject = %q", rec.ns[0].Subject)
	}
}

func TestRuleWindowIsLimitedForEveryRule(t *testing.T) {
	ctx := context.Background()
	s := newFixture(t)
	wide := store.AlarmRule{
		Name: "wide", Filter: store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 7*86400 + 1,
		NotifyChannel: "log", Enabled: true,
	}
	_, err := s.s.CreateRule(ctx, wide, now)
	if !errors.Is(err, store.ErrInvalidAlarmRule) || !strings.Contains(err.Error(), "at most 604800") {
		t.Fatalf("wide rule err = %v, want invalid with at most 604800", err)
	}
	if _, err := s.s.PreviewAlarmRule(ctx, wide, "24h", now); !errors.Is(err, store.ErrInvalidAlarmRule) || !strings.Contains(err.Error(), "at most 604800") {
		t.Fatalf("wide preview err = %v, want invalid with at most 604800", err)
	}
}
