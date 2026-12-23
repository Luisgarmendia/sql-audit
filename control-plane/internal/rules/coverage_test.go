package rules

import (
	"context"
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

	t.Run("threshold above one", func(t *testing.T) {
		f := newFixture(t)
		three := 3
		r, rec := f.activate("offhours", TemplateInputs{Threshold: &three}), &recorder{}
		for range 3 {
			f.change(m(-1))
		}
		f.tick(rec, m(0))
		f.resolveActive(r, m(1))
		f.tick(rec, m(2))
		f.expect(r, rec, 1, 1, "nothing new")
		f.change(m(3))
		f.tick(rec, m(4))
		f.expect(r, rec, 2, 2, "a fourth change")
	})
}
