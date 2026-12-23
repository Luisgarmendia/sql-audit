package rules

import (
	"context"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func (f *fixture) resolveActive(r store.AlarmRule, at time.Time) {
	f.t.Helper()
	for _, inc := range f.incidents(r) {
		if inc.Status == store.IncidentResolved {
			continue
		}
		if err := f.s.ResolveIncidentBy(context.Background(), inc.ID, "ana", at); err != nil {
			f.t.Fatal(err)
		}
	}
}

func (f *fixture) change(at time.Time) {
	f.t.Helper()
	f.add("permission", "ADD_MEMBER", "alice", "h", true, at)
}

func (f *fixture) expect(r store.AlarmRule, rec *recorder, incidents, notifications int, when string) {
	f.t.Helper()
	if got := f.incidents(r); len(got) != incidents || rec.count() != notifications {
		f.t.Fatalf("%s: incidents = %d notifications = %d, want %d and %d", when, len(got), rec.count(), incidents, notifications)
	}
}

// Once resolved, the events of an incident never alert again, and any event it
// does not cover does, at the next tick. now is a Sunday: every permission
// change is outside working hours.
func TestResolvedConditionalIncident(t *testing.T) {
	m := func(n int) time.Time { return now.Add(time.Duration(n) * time.Minute) }

	t.Run("second break-in ten minutes after resolving", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("bfok", TemplateInputs{}), &recorder{}
		f.fails("alice", "h", 10, m(-2))
		f.succeed("alice", "h", m(-1))
		f.tick(rec, m(0))
		f.resolveActive(r, m(1))
		// the eleventh failure and a plain login are not new facts
		f.fails("alice", "h", 1, m(2))
		f.tick(rec, m(3))
		f.succeed("alice", "h", m(4))
		f.tick(rec, m(5))
		f.expect(r, rec, 1, 1, "no new success after failures")
		f.fails("alice", "h", 5, m(9))
		f.succeed("alice", "h", m(10))
		f.tick(rec, m(11))
		f.tick(rec, m(12))
		f.expect(r, rec, 2, 2, "second break-in")
		f.resolveActive(r, m(13))
		f.tick(rec, m(14))
		f.tick(rec, m(50))
		f.expect(r, rec, 2, 2, "resolved again")
	})

	t.Run("event stored after the last tick and before the resolve", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("offhours", TemplateInputs{}), &recorder{}
		f.change(m(-1))
		f.tick(rec, m(0))
		f.change(m(1))
		f.resolveActive(r, m(2))
		f.tick(rec, m(3))
		f.expect(r, rec, 2, 2, "unseen event")
	})

	t.Run("event that happened earlier and arrives after the resolve", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("offhours", TemplateInputs{}), &recorder{}
		f.change(m(-1))
		f.tick(rec, m(0))
		f.resolveActive(r, m(1))
		f.change(m(-30))
		f.tick(rec, m(2))
		f.tick(rec, m(3))
		f.expect(r, rec, 2, 2, "late event")
	})

	t.Run("events absorbed by the active incident are covered", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("offhours", TemplateInputs{}), &recorder{}
		f.change(m(-1))
		f.tick(rec, m(0))
		f.change(m(1))
		f.tick(rec, m(2))
		f.resolveActive(r, m(3))
		f.tick(rec, m(4))
		f.expect(r, rec, 1, 1, "absorbed")
	})

	t.Run("silence is honoured as configured", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("offhours", TemplateInputs{SilenceMinutes: 30}), &recorder{}
		f.change(m(-1))
		f.tick(rec, m(0))
		f.resolveActive(r, m(1))
		f.change(m(2))
		f.tick(rec, m(3))
		f.expect(r, rec, 2, 1, "inside the silence")
		f.resolveActive(r, m(4))
		f.change(m(40))
		f.tick(rec, m(41))
		f.expect(r, rec, 3, 2, "after the silence")
	})

	t.Run("a longer window does not bring covered events back", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("offhours", TemplateInputs{}), &recorder{}
		f.change(m(-1))
		f.tick(rec, m(0))
		f.tick(rec, m(120)) // resolved and cleared by the engine
		r.WindowSeconds = 86400
		if _, err := f.s.UpdateRule(context.Background(), r); err != nil {
			t.Fatal(err)
		}
		f.tick(rec, m(121))
		f.expect(r, rec, 1, 1, "wider window")
	})

}

// A new incident counts, lists and announces only what the resolved ones do not
// cover.
func TestNewIncidentLeavesOutCoveredEvents(t *testing.T) {
	ctx := context.Background()
	m := func(n int) time.Time { return now.Add(time.Duration(n) * time.Minute) }
	listed := func(t *testing.T, f *fixture, r store.AlarmRule, inc store.Incident) []string {
		t.Helper()
		r.TimeZone = time.UTC
		from, to := store.IncidentRange(inc, r, m(60))
		events, total, err := f.s.IncidentEvents(ctx, store.IncidentScope{Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey,
			From: from, To: to}, 100, 0)
		if err != nil || total != len(events) {
			t.Fatalf("events = %d of %d, %v", len(events), total, err)
		}
		var at []string
		for _, e := range events {
			at = append(at, e.OccurredAt.Format("15:04"))
		}
		slices.Sort(at)
		return at
	}
	check := func(t *testing.T, f *fixture, r store.AlarmRule, rec *recorder, first, second []string) {
		t.Helper()
		incs := f.incidents(r) // newest first
		if len(incs) != 2 || rec.count() != 2 || incs[0].EventCount != len(second) || rec.ns[1].EventCount != len(second) {
			t.Fatalf("incidents = %+v, notifications = %+v, want %d new events", incs, rec.ns, len(second))
		}
		if got := listed(t, f, r, incs[0]); !slices.Equal(got, second) {
			t.Errorf("new incident lists %v, want %v", got, second)
		}
		if got := listed(t, f, r, incs[1]); !slices.Equal(got, first) {
			t.Errorf("resolved incident lists %v, want %v", got, first)
		}
	}

	t.Run("bfok, threshold one", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("bfok", TemplateInputs{}), &recorder{}
		f.fails("alice", "h", 5, m(-2))
		f.succeed("alice", "h", m(-1))
		f.tick(rec, m(0))
		f.resolveActive(r, m(0))
		f.fails("alice", "h", 5, m(1))
		f.succeed("alice", "h", m(1).Add(time.Second))
		f.tick(rec, m(2))
		f.tick(rec, m(3))
		check(t, f, r, rec, []string{"11:59"}, []string{"12:01"})
	})

	t.Run("threshold three", func(t *testing.T) {
		f := newFixture(t)
		three := 3
		r, rec := f.activate("offhours", TemplateInputs{Threshold: &three}), &recorder{}
		for range 3 {
			f.change(m(-1))
		}
		f.tick(rec, m(0))
		f.resolveActive(r, m(0))
		f.change(m(1))
		f.change(m(1))
		f.tick(rec, m(2))
		f.expect(r, rec, 1, 1, "two covered events do not count with two new ones")
		f.change(m(3))
		f.tick(rec, m(4))
		check(t, f, r, rec, []string{"11:59", "11:59", "11:59"}, []string{"12:01", "12:01", "12:03"})
		// a second resolve: neither earlier incident counts again
		f.resolveActive(r, m(5))
		f.change(m(6))
		f.change(m(6))
		f.tick(rec, m(7))
		f.expect(r, rec, 2, 2, "covered by two resolved incidents")
		if got := listed(t, f, r, f.incidents(r)[0]); len(got) != 3 {
			t.Errorf("second incident lists %v", got)
		}
	})
}

func TestWidenedWindowAfterTwoResolvedIncidents(t *testing.T) {
	f := newFixture(t)
	r, rec := f.activate("offhours", TemplateInputs{}), &recorder{}
	f.change(now.Add(-time.Minute))
	f.tick(rec, now)
	f.resolveActive(r, now.Add(time.Second))
	f.change(now.Add(2 * time.Hour))
	f.tick(rec, now.Add(2*time.Hour))
	f.resolveActive(r, now.Add(2*time.Hour+time.Second))
	r.WindowSeconds = 86400
	if _, err := f.s.UpdateRule(context.Background(), r); err != nil {
		t.Fatal(err)
	}
	f.tick(rec, now.Add(3*time.Hour))
	f.expect(r, rec, 2, 2, "widened window")
}

// Cleaning up old coverage never lets a resolved event alert again, with the
// events kept forever and the window as wide as it can be.
func TestCoverageCleanupNeverRealerts(t *testing.T) {
	ctx := context.Background()
	const day = 24 * time.Hour
	f := newFixture(t)
	r, rec := f.activate("offhours", TemplateInputs{}), &recorder{}
	f.change(now.Add(-time.Minute))
	f.tick(rec, now)
	f.resolveActive(r, now.Add(time.Second))
	widen := func() {
		t.Helper()
		r.WindowSeconds = 7 * 86400
		if _, err := f.s.UpdateRule(ctx, r); err != nil {
			t.Fatal(err)
		}
	}
	widen()
	e := engine(f, rec)
	// around the age at which coverage goes: before, at and after it
	for _, at := range []time.Duration{day, 7*day - 2*time.Minute, 7*day - time.Minute, 7*day + time.Minute, 30 * day} {
		for range 3 {
			if err := e.Evaluate(ctx, now.Add(at)); err != nil {
				t.Fatal(err)
			}
		}
		f.expect(r, rec, 1, 1, at.String())
	}
	r.WindowSeconds = 7*86400 + 1
	if _, err := f.s.UpdateRule(ctx, r); err == nil || !strings.Contains(err.Error(), "at most 604800") {
		t.Errorf("wider than the cleanup allows: %v", err)
	}
}
