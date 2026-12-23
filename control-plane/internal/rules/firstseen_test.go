package rules

import (
	"context"
	"errors"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const day = 24 * time.Hour

// rowsEvent stores a statement whose raw carries the counts, as the agent
// writes it.
func (f *fixture) rowsEvent(principal, raw string, ok bool, at time.Time) {
	f.t.Helper()
	f.seq++
	if err := f.s.Insert(context.Background(), store.Event{
		ID: "r" + strconv.FormatUint(f.seq, 10), OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
		Category: "dml", Action: "SELECT", Principal: principal, Success: ok, Severity: "info", SessionID: "s",
		SequenceNo: f.seq, Raw: raw,
	}); err != nil {
		f.t.Fatal(err)
	}
}

// learning is past after this: the rule is activated at now.
var learnt = now.Add(8 * day)

func (f *fixture) newhost(rec *recorder) store.AlarmRule {
	f.t.Helper()
	r := f.activate("newhost", TemplateInputs{})
	f.tick(rec, now)
	return r
}

func TestFirstLoginFromHost(t *testing.T) {
	m := func(n int) time.Time { return learnt.Add(time.Duration(n) * time.Minute) }
	for _, c := range []struct {
		name   string
		stored func(f *fixture) // before activation
		events func(f *fixture) // after the learning period
		want   int
	}{
		{"new pair", nil, func(f *fixture) { f.succeed("alice", "h", m(-1)) }, 1},
		{"learnt from stored events", func(f *fixture) { f.succeed("alice", "h", now.Add(-30*day)) },
			func(f *fixture) { f.succeed("alice", "h", m(-1)) }, 0},
		{"case does not make it new", func(f *fixture) { f.succeed("Alice", "Host1", now.Add(-day)) },
			func(f *fixture) { f.succeed("alice", "host1", m(-1)) }, 0},
		{"new host of a known account", func(f *fixture) { f.succeed("alice", "h", now.Add(-day)) },
			func(f *fixture) { f.succeed("alice", "other", m(-1)) }, 1},
		{"a failed login is not an access", func(f *fixture) { f.fails("alice", "h", 1, now.Add(-day)) },
			func(f *fixture) { f.succeed("alice", "h", m(-1)) }, 1},
		{"a failed login alone", nil, func(f *fixture) { f.fails("alice", "h", 1, m(-1)) }, 0},
		{"a logout", nil, func(f *fixture) { f.add("login", "LOGOUT", "alice", "h", true, m(-1)) }, 0},
		{"no client host", nil, func(f *fixture) { f.succeed("alice", "", m(-1)) }, 0},
		{"two logins of a new pair", nil, func(f *fixture) { f.succeed("alice", "h", m(-2)); f.succeed("alice", "h", m(-1)) }, 1},
	} {
		t.Run(c.name, func(t *testing.T) {
			f, rec := newFixture(t), &recorder{}
			if c.stored != nil {
				c.stored(f)
			}
			r := f.newhost(rec)
			c.events(f)
			f.tick(rec, learnt)
			f.tick(rec, m(1))
			f.expect(r, rec, c.want, c.want, c.name)
		})
	}
}

func TestFirstLoginLearningPeriodAndLateEvents(t *testing.T) {
	t.Run("recorded without alerting while learning", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.newhost(rec)
		during := now.Add(7*day - time.Minute)
		f.succeed("alice", "h", during)
		f.tick(rec, during.Add(time.Second))
		f.succeed("alice", "h", learnt)
		f.tick(rec, learnt.Add(time.Minute))
		f.expect(r, rec, 0, 0, "learnt while learning")
		f.succeed("bob", "h", now.Add(7*day))
		f.tick(rec, now.Add(7*day+time.Minute))
		f.expect(r, rec, 1, 1, "first instant after learning")
	})

	t.Run("a shorter learning period", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.activate("newhost", TemplateInputs{FirstSeen: &store.AlarmFirstSeen{LearningDays: 1}})
		f.tick(rec, now)
		f.succeed("alice", "h", now.Add(2*day))
		f.tick(rec, now.Add(2*day+time.Minute))
		f.expect(r, rec, 1, 1, "after one day")
	})

	// an outage delivers a login after its window: it was never evaluated, but
	// the pair is not new the next time
	t.Run("an earlier login delivered late", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.newhost(rec)
		f.tick(rec, learnt)
		f.succeed("alice", "h", learnt.Add(-2*day))
		f.succeed("alice", "h", learnt.Add(time.Minute))
		f.tick(rec, learnt.Add(2*time.Minute))
		f.expect(r, rec, 0, 0, "seen two days ago")
	})

	t.Run("an earlier login delivered after the alert does not alert again", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.newhost(rec)
		f.succeed("alice", "h", learnt.Add(-time.Minute))
		f.tick(rec, learnt)
		f.resolveActive(r, learnt.Add(time.Second))
		f.succeed("alice", "h", learnt.Add(-10*time.Minute))
		f.succeed("alice", "h", learnt.Add(time.Minute))
		f.tick(rec, learnt.Add(2*time.Minute))
		f.tick(rec, learnt.Add(2*time.Hour))
		f.expect(r, rec, 1, 1, "one alert per pair")
	})
}

func TestMassRows(t *testing.T) {
	at := now.Add(-time.Minute)
	five := 5
	for _, c := range []struct {
		name string
		raw  string
		ok   bool
		over *int
		want int
	}{
		{"returned above", `{"response_rows":10001}`, true, nil, 1},
		{"affected above", `{"affected_rows":10001,"response_rows":0}`, true, nil, 1},
		{"at the limit", `{"affected_rows":10000,"response_rows":10000}`, true, nil, 0},
		{"own limit", `{"response_rows":6}`, true, &five, 1},
		{"no counts", `{"statement":"select * from t"}`, true, &five, 0},
		{"null counts", `{"affected_rows":null}`, true, &five, 0},
		{"count only in the statement text", `{"statement":"response_rows\": 99"}`, true, &five, 0},
		{"raw that is not json", `not json affected_rows"`, true, &five, 0},
		{"failed statement", `{"response_rows":20000}`, false, nil, 0},
	} {
		t.Run(c.name, func(t *testing.T) {
			f, rec := newFixture(t), &recorder{}
			r := f.activate("massread", TemplateInputs{RowsOver: c.over})
			f.rowsEvent("alice", c.raw, c.ok, at)
			f.tick(rec, now)
			f.expect(r, rec, c.want, c.want, c.name)
		})
	}
	t.Run("a second mass read after resolving", func(t *testing.T) {
		f, rec := newFixture(t), &recorder{}
		r := f.activate("massread", TemplateInputs{})
		f.rowsEvent("alice", `{"response_rows":20000}`, true, at)
		f.tick(rec, now)
		f.resolveActive(r, now.Add(time.Second))
		f.tick(rec, now.Add(time.Minute))
		f.expect(r, rec, 1, 1, "covered")
		f.rowsEvent("alice", `{"response_rows":20000}`, true, now.Add(2*time.Minute))
		f.tick(rec, now.Add(3*time.Minute))
		f.expect(r, rec, 2, 2, "new read")
	})
}

func TestFirstSeenAndRowsValidation(t *testing.T) {
	f := newFixture(t)
	zero, big := 0, 1_000_000_001
	ok := 1
	for name, c := range map[string]struct {
		id   string
		in   TemplateInputs
		want string
	}{
		"no learning":    {"newhost", TemplateInputs{FirstSeen: &store.AlarmFirstSeen{}}, "first_seen learning_days"},
		"long learning":  {"newhost", TemplateInputs{FirstSeen: &store.AlarmFirstSeen{LearningDays: 366}}, "first_seen learning_days"},
		"zero rows":      {"massread", TemplateInputs{RowsOver: &zero}, "rows_over"},
		"too many rows":  {"massread", TemplateInputs{RowsOver: &big}, "rows_over"},
		"rows not taken": {"newhost", TemplateInputs{RowsOver: &ok}, "does not take rows_over"},
		"learning not taken": {"massread", TemplateInputs{FirstSeen: &store.AlarmFirstSeen{LearningDays: 1}},
			"does not take first_seen"},
	} {
		t.Run(name, func(t *testing.T) {
			rule, err := templateByID(t, c.id).Rule(c.in)
			if err == nil {
				_, err = f.s.CreateRule(context.Background(), rule, now)
			}
			if !errors.Is(err, store.ErrInvalidAlarmRule) || !strings.Contains(err.Error(), c.want) {
				t.Errorf("err = %v, want %q", err, c.want)
			}
		})
	}
}

// Shared memory and named pipe logins carry a marker instead of an address: it
// is one host, so it alerts at most once per account, not on every login.
func TestFirstLoginLocalMarker(t *testing.T) {
	f, rec := newFixture(t), &recorder{}
	f.succeed("known", "local machine", now.Add(-day))
	r := f.newhost(rec)
	for i := range 3 {
		at := learnt.Add(time.Duration(i) * time.Hour)
		f.succeed("known", "local machine", at)
		f.succeed("alice", "local machine", at)
		f.tick(rec, at.Add(time.Minute))
		f.resolveActive(r, at.Add(2*time.Minute))
	}
	f.expect(r, rec, 1, 1, "local logins")
}
