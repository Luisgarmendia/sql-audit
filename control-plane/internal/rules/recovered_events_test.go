package rules

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func (f *fixture) addRecovered(category, action, principal, host string, ok bool, at time.Time) {
	f.t.Helper()
	f.seq++
	var h *string
	if host != "" {
		hostCopy := host
		h = &hostCopy
	}
	if err := f.s.Insert(context.Background(), store.Event{
		ID: fmt.Sprintf("rec-%d", f.seq), OccurredAt: at, ReceivedAt: at, InstanceID: "i1",
		Engine: "sql_server", Category: category, Action: action, Principal: principal, ClientHost: h,
		Success: ok, Severity: "info", SessionID: "s", SequenceNo: f.seq, Raw: "{}",
		Recovered: true,
	}); err != nil {
		f.t.Fatal(err)
	}
}

func (f *fixture) recoveredFails(principal, host string, n int, end time.Time) {
	f.t.Helper()
	for i := 0; i < n; i++ {
		f.addRecovered("login", "LOGIN_FAILED", principal, host, false, end.Add(-time.Duration(i)*time.Second))
	}
}

func TestRecoveredEventsDoNotOpenPlainThresholdIncidents(t *testing.T) {
	ctx := context.Background()
	t.Run("recovered only", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.rule("log", "", true)
		f.recoveredFails("alice", "h", 5, now.Add(-time.Second))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 0, 0, "recovered-only events")
	})

	t.Run("mixed normal and recovered", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.rule("log", "", true)
		f.failures("alice", "i1", 4, now.Add(-2*time.Minute))
		f.recoveredFails("alice", "h", 5, now.Add(-30*time.Second))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 0, 0, "four normal failures below threshold")
		f.event("alice", "i1", "LOGIN_FAILED", now.Add(-time.Second))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 1, 1, "normal failures reach threshold")
		incs := f.incidents(r)
		if len(incs) != 1 || incs[0].EventCount != 5 {
			t.Fatalf("incident = %+v, want one incident with event_count 5", incs)
		}
	})
}

func TestRecoveredEventsDoNotTriggerAfterFailuresRule(t *testing.T) {
	ctx := context.Background()
	t.Run("recovered failures do not count before success", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.activate("bfok", TemplateInputs{})
		f.recoveredFails("alice", "h", 5, now.Add(-2*time.Minute))
		f.succeed("alice", "h", now.Add(-time.Minute))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 0, 0, "recovered failures")
	})

	t.Run("recovered success is not a success after failures", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.activate("bfok", TemplateInputs{})
		f.fails("alice", "h", 5, now.Add(-2*time.Minute))
		f.addRecovered("login", "LOGIN_SUCCEEDED", "alice", "h", true, now.Add(-time.Minute))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 0, 0, "recovered success")
	})

	t.Run("mixed normal and recovered failures", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.activate("bfok", TemplateInputs{})
		f.fails("alice", "h", 4, now.Add(-3*time.Minute))
		f.recoveredFails("alice", "h", 3, now.Add(-2*time.Minute))
		f.succeed("alice", "h", now.Add(-time.Minute))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 0, 0, "four normal failures below threshold")
		f.fails("alice", "h", 1, now.Add(-90*time.Second))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 1, 1, "five normal failures reach threshold")
	})

	t.Run("normal failures still alert", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.activate("bfok", TemplateInputs{})
		f.fails("alice", "h", 5, now.Add(-2*time.Minute))
		f.succeed("alice", "h", now.Add(-time.Minute))
		if err := engine(f, rec).Evaluate(ctx, now); err != nil {
			t.Fatal(err)
		}
		f.expect(r, rec, 1, 1, "normal failures and success")
	})
}

func TestRecoveredEventsDoNotLearnFirstSeen(t *testing.T) {
	m := func(n int) time.Time { return learnt.Add(time.Duration(n) * time.Minute) }

	t.Run("recovered stored login is not a learnt baseline", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		f.addRecovered("login", "LOGIN_SUCCEEDED", "alice", "h", true, now.Add(-30*day))
		r := f.newhost(rec)
		f.succeed("alice", "h", m(-1))
		f.tick(rec, learnt)
		f.tick(rec, m(1))
		f.expect(r, rec, 1, 1, "recovered stored login ignored")
	})

	t.Run("only normal stored logins are learnt", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		f.addRecovered("login", "LOGIN_SUCCEEDED", "alice", "h", true, now.Add(-30*day))
		f.succeed("bob", "h", now.Add(-30*day))
		r := f.newhost(rec)
		f.succeed("bob", "h", m(-3))
		f.tick(rec, learnt)
		f.expect(r, rec, 0, 0, "normal stored login learnt")
		f.succeed("alice", "h", m(10))
		f.tick(rec, m(11))
		f.expect(r, rec, 1, 1, "recovered stored login not learnt")
	})

	t.Run("recovered logins after activation do not alert", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.newhost(rec)
		f.addRecovered("login", "LOGIN_SUCCEEDED", "carol", "h", true, m(-1))
		f.tick(rec, learnt)
		f.tick(rec, m(1))
		f.expect(r, rec, 0, 0, "recovered login after activation")
	})

	t.Run("a normal login after recovered history still alerts as new", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.newhost(rec)
		f.addRecovered("login", "LOGIN_SUCCEEDED", "dave", "h", true, m(-10))
		f.succeed("dave", "h", m(1))
		f.tick(rec, m(2))
		f.expect(r, rec, 1, 1, "normal login after recovered history")
	})
}
