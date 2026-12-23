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

// add stores one event at at; host "" means no client host.
func (f *fixture) add(category, action, principal, host string, ok bool, at time.Time) {
	f.t.Helper()
	f.seq++
	var h *string
	if host != "" {
		h = &host
	}
	if err := f.s.Insert(context.Background(), store.Event{
		ID: "c" + time.Duration(f.seq).String(), OccurredAt: at, ReceivedAt: at, InstanceID: "i1",
		Engine: "sql_server", Category: category, Action: action, Principal: principal, ClientHost: h,
		Success: ok, Severity: "info", SessionID: "s", SequenceNo: f.seq, Raw: "{}",
	}); err != nil {
		f.t.Fatal(err)
	}
}

// fails stores n failed logins, one second apart, the last one at end.
func (f *fixture) fails(principal, host string, n int, end time.Time) {
	f.t.Helper()
	for i := range n {
		f.add("login", "LOGIN_FAILED", principal, host, false, end.Add(-time.Duration(i)*time.Second))
	}
}

func (f *fixture) succeed(principal, host string, at time.Time) {
	f.t.Helper()
	f.add("login", "LOGIN_SUCCEEDED", principal, host, true, at)
}

func (f *fixture) activate(id string, in TemplateInputs) store.AlarmRule {
	f.t.Helper()
	rule, err := templateByID(f.t, id).Rule(in)
	if err != nil {
		f.t.Fatal(err)
	}
	created, err := f.s.CreateRule(context.Background(), rule, now)
	if err != nil {
		f.t.Fatal(err)
	}
	return created
}

// tick evaluates with a new engine, as after a restart.
func (f *fixture) tick(rec Notifier, at time.Time) {
	f.t.Helper()
	if err := engine(f, rec).Evaluate(context.Background(), at); err != nil {
		f.t.Fatal(err)
	}
}

func (f *fixture) incidents(r store.AlarmRule) []store.Incident {
	f.t.Helper()
	incs, err := f.s.ListIncidents(context.Background(), r.ID)
	if err != nil {
		f.t.Fatal(err)
	}
	return incs
}

func TestSuccessAfterFailures(t *testing.T) {
	ago := func(d time.Duration) time.Time { return now.Add(-d) }
	for _, c := range []struct {
		name   string
		events func(f *fixture)
		want   int
	}{
		{"five failures then success", func(f *fixture) {
			f.fails("alice", "h", 5, ago(2*time.Minute))
			f.succeed("alice", "h", ago(time.Minute))
		}, 1},
		{"four failures", func(f *fixture) {
			f.fails("alice", "h", 4, ago(2*time.Minute))
			f.succeed("alice", "h", ago(time.Minute))
		}, 0},
		{"oldest failure exactly 300 s before", func(f *fixture) {
			f.fails("alice", "h", 4, ago(2*time.Minute))
			f.fails("alice", "h", 1, ago(6*time.Minute))
			f.succeed("alice", "h", ago(time.Minute))
		}, 1},
		{"oldest failure 301 s before", func(f *fixture) {
			f.fails("alice", "h", 4, ago(2*time.Minute))
			f.fails("alice", "h", 1, ago(6*time.Minute+time.Second))
			f.succeed("alice", "h", ago(time.Minute))
		}, 0},
		{"success before the failures", func(f *fixture) {
			f.succeed("alice", "h", ago(3*time.Minute))
			f.fails("alice", "h", 5, ago(2*time.Minute))
		}, 0},
		{"failures from another host", func(f *fixture) {
			f.fails("alice", "other", 5, ago(2*time.Minute))
			f.succeed("alice", "h", ago(time.Minute))
		}, 0},
		{"failures of another principal", func(f *fixture) {
			f.fails("bob", "h", 5, ago(2*time.Minute))
			f.succeed("alice", "h", ago(time.Minute))
		}, 0},
		{"an earlier success used up the failures", func(f *fixture) {
			f.fails("alice", "h", 5, ago(70*time.Minute))
			f.succeed("alice", "h", ago(61*time.Minute)) // outside the rule window
			f.succeed("alice", "h", ago(59*time.Minute))
		}, 0},
		{"a logout does not use up the failures", func(f *fixture) {
			f.fails("alice", "h", 5, ago(3*time.Minute))
			f.add("login", "LOGOUT", "alice", "h", true, ago(2*time.Minute))
			f.succeed("alice", "h", ago(time.Minute))
		}, 1},
		{"a logout is not a successful login", func(f *fixture) {
			f.fails("alice", "h", 5, ago(3*time.Minute))
			f.add("login", "LOGOUT", "alice", "h", true, ago(2*time.Minute))
		}, 0},
	} {
		t.Run(c.name, func(t *testing.T) {
			f := newFixture(t)
			r := f.activate("bfok", TemplateInputs{})
			c.events(f)
			rec := &recorder{}
			f.tick(rec, now)
			if incs := f.incidents(r); len(incs) != c.want || rec.count() != c.want {
				t.Fatalf("incidents = %+v, notifications = %d, want %d", incs, rec.count(), c.want)
			}
		})
	}
}

func TestSuccessAfterFailuresAlertsOnce(t *testing.T) {
	f := newFixture(t)
	r := f.activate("bfok", TemplateInputs{})
	f.fails("alice", "h", 6, now.Add(-2*time.Minute))
	f.succeed("alice", "h", now.Add(-time.Minute))
	f.succeed("alice", "h", now.Add(-30*time.Second))
	rec := &recorder{}
	f.tick(rec, now)
	f.tick(rec, now.Add(time.Minute))
	incs := f.incidents(r)
	if len(incs) != 1 || incs[0].EventCount != 1 || rec.count() != 1 ||
		incs[0].GroupKey != `{"principal":"alice","client_host":"h"}` {
		t.Fatalf("incidents = %+v, notifications = %d", incs, rec.count())
	}
}

func TestSuccessAfterFailuresActivationValues(t *testing.T) {
	f := newFixture(t)
	r := f.activate("bfok", TemplateInputs{AfterFailures: &store.AlarmFailures{Count: 2, WindowSeconds: 30}})
	f.fails("alice", "h", 2, now.Add(-time.Minute))
	f.succeed("alice", "h", now.Add(-40*time.Second))
	f.fails("bob", "h", 2, now.Add(-2*time.Minute))
	f.succeed("bob", "h", now.Add(-time.Minute))
	f.tick(&recorder{}, now)
	incs := f.incidents(r)
	if len(incs) != 1 || !strings.Contains(incs[0].GroupKey, "alice") {
		t.Fatalf("incidents = %+v", incs)
	}
}

// Events arrive in batches: what is stored late still alerts while the success
// is inside the rule window, and never twice.
func TestSuccessAfterFailuresLateArrival(t *testing.T) {
	f := newFixture(t)
	r := f.activate("bfok", TemplateInputs{})
	success := now.Add(-time.Minute)
	f.succeed("alice", "h", success)
	rec := &recorder{}
	f.tick(rec, now)
	if len(f.incidents(r)) != 0 {
		t.Fatal("fired without failures")
	}
	// the failures arrive 50 minutes later
	f.fails("alice", "h", 5, success.Add(-time.Second))
	late := success.Add(50 * time.Minute)
	f.tick(rec, late)
	f.tick(rec, late.Add(time.Minute))
	if incs := f.incidents(r); len(incs) != 1 || rec.count() != 1 {
		t.Fatalf("incidents = %+v, notifications = %d, want 1", incs, rec.count())
	}
	// past the window the incident resolves and nothing is raised again
	f.tick(rec, success.Add(time.Hour+time.Second))
	f.tick(rec, success.Add(2*time.Hour))
	incs := f.incidents(r)
	if len(incs) != 1 || incs[0].Status != store.IncidentResolved || rec.count() != 1 {
		t.Fatalf("after the window: %+v, notifications = %d", incs, rec.count())
	}
	// the next attack is a new incident
	next := success.Add(3 * time.Hour)
	f.fails("alice", "h", 5, next.Add(-time.Second))
	f.succeed("alice", "h", next)
	f.tick(rec, next.Add(time.Minute))
	if len(f.incidents(r)) != 2 || rec.count() != 2 {
		t.Fatalf("second attack: %d incidents, %d notifications", len(f.incidents(r)), rec.count())
	}
}

// Resolving while the matching event is still inside the window must not open
// the same alert again.
func TestConditionalRuleStaysResolved(t *testing.T) {
	ctx := context.Background()
	for id, events := range map[string]func(f *fixture){
		"bfok": func(f *fixture) {
			f.fails("alice", "h", 5, now.Add(-2*time.Minute))
			f.succeed("alice", "h", now.Add(-time.Minute))
		},
		"offhours": func(f *fixture) { // now is a Sunday
			f.add("permission", "ADD_MEMBER", "alice", "h", true, now.Add(-time.Minute))
		},
	} {
		t.Run(id, func(t *testing.T) {
			f := newFixture(t)
			r := f.activate(id, TemplateInputs{})
			events(f)
			rec := &recorder{}
			f.tick(rec, now)
			incs := f.incidents(r)
			if len(incs) != 1 {
				t.Fatalf("incidents = %+v", incs)
			}
			if err := f.s.ResolveIncidentBy(ctx, incs[0].ID, "ana", now.Add(time.Second)); err != nil {
				t.Fatal(err)
			}
			f.tick(rec, now.Add(time.Minute))
			f.tick(rec, now.Add(30*time.Minute))
			if incs := f.incidents(r); len(incs) != 1 || rec.count() != 1 {
				t.Fatalf("incidents = %+v, notifications = %d, want 1", incs, rec.count())
			}
		})
	}
}

// A rule without the new conditions keeps the previous behaviour: resolving it
// with no event after the close lets the next tick open it again.
func TestPlainRuleResolveUnchanged(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	r := f.rule("log", "", true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	f.tick(rec, now)
	if err := f.s.ResolveIncidentBy(ctx, f.incidents(r)[0].ID, "ana", now.Add(time.Second)); err != nil {
		t.Fatal(err)
	}
	f.tick(rec, now.Add(time.Minute))
	if len(f.incidents(r)) != 2 || rec.count() != 2 {
		t.Fatalf("incidents = %d notifications = %d, want 2", len(f.incidents(r)), rec.count())
	}
}

func TestConditionalRuleSilenceAndEscalation(t *testing.T) {
	ctx := context.Background()
	t.Run("silence", func(t *testing.T) {
		f := newFixture(t)
		r := f.activate("offhours", TemplateInputs{SilenceMinutes: 600})
		rec := &recorder{}
		f.add("permission", "ADD_MEMBER", "alice", "h", true, now.Add(-time.Minute))
		f.tick(rec, now)
		f.tick(rec, now.Add(2*time.Hour)) // resolves and clears
		f.add("permission", "ADD_MEMBER", "alice", "h", true, now.Add(3*time.Hour))
		f.tick(rec, now.Add(3*time.Hour+time.Minute))
		if len(f.incidents(r)) != 2 || rec.count() != 1 {
			t.Fatalf("incidents = %d notifications = %d, want 2 and 1", len(f.incidents(r)), rec.count())
		}
	})
	t.Run("escalation", func(t *testing.T) {
		f := newFixture(t)
		r := f.activate("offhours", TemplateInputs{})
		rec := &recorder{}
		// 2026-02-28 is a Saturday: the whole run is outside the schedule
		start := time.Date(2026, 2, 28, 7, 0, 0, 0, time.UTC)
		for i := range 60 { // every 30 minutes for 30 hours
			at := start.Add(time.Duration(i) * 30 * time.Minute)
			f.add("permission", "ADD_MEMBER", "alice", "h", true, at)
			f.tick(rec, at.Add(time.Minute))
			if i == 0 {
				if err := f.s.ResolveIncidentBy(ctx, f.incidents(r)[0].ID, "ana", at.Add(2*time.Minute)); err != nil {
					t.Fatal(err)
				}
			}
		}
		if len(f.incidents(r)) != 1 || rec.count() != 2 || rec.ns[1].Subject != "sigue ocurriendo" {
			t.Fatalf("incidents = %d notifications = %+v", len(f.incidents(r)), rec.ns)
		}
	})
}

func TestOutsideSchedule(t *testing.T) {
	utc := func(month time.Month, day, hour, min, sec int) time.Time {
		return time.Date(2026, month, day, hour, min, sec, 0, time.UTC)
	}
	night := &store.AlarmSchedule{Days: []string{"fri"}, From: "22:00", To: "06:00"}
	whole := &store.AlarmSchedule{Days: []string{"mon"}, From: "00:00", To: "24:00"}
	for _, c := range []struct {
		name, zone string // zone "" is the platform default, UTC-6
		schedule   *store.AlarmSchedule
		at         time.Time
		want       int
	}{
		{"monday before eight", "", nil, utc(3, 2, 13, 59, 59), 1},
		{"monday at eight", "", nil, utc(3, 2, 14, 0, 0), 0},
		{"monday before six pm", "", nil, utc(3, 2, 23, 59, 59), 0},
		{"monday at six pm", "", nil, utc(3, 3, 0, 0, 0), 1},
		{"saturday noon", "", nil, utc(3, 7, 18, 0, 0), 1},
		{"winter friday at eight", "America/New_York", nil, utc(3, 6, 13, 0, 0), 0},
		{"winter friday before eight", "America/New_York", nil, utc(3, 6, 12, 30, 0), 1},
		{"summer monday at eight", "America/New_York", nil, utc(3, 9, 12, 0, 0), 0},
		{"summer monday before eight", "America/New_York", nil, utc(3, 9, 11, 59, 0), 1},
		{"night shift, friday evening", "UTC", night, utc(3, 6, 23, 0, 0), 0},
		{"night shift, saturday early", "UTC", night, utc(3, 7, 5, 59, 59), 0},
		{"night shift, saturday at six", "UTC", night, utc(3, 7, 6, 0, 0), 1},
		{"night shift, friday early belongs to thursday", "UTC", night, utc(3, 6, 5, 0, 0), 1},
		{"night shift, friday before ten pm", "UTC", night, utc(3, 6, 21, 59, 59), 1},
		{"whole day, last second", "UTC", whole, utc(3, 2, 23, 59, 59), 0},
		{"whole day, next day", "UTC", whole, utc(3, 3, 0, 0, 0), 1},
	} {
		t.Run(c.name, func(t *testing.T) {
			f := newFixture(t)
			if c.zone != "" {
				if err := f.s.SaveTimeZone(context.Background(), c.zone); err != nil {
					t.Fatal(err)
				}
			}
			r := f.activate("offhours", TemplateInputs{OutsideSchedule: c.schedule})
			f.add("permission", "ADD_MEMBER", "alice", "h", true, c.at)
			f.tick(&recorder{}, c.at.Add(time.Minute))
			if got := len(f.incidents(r)); got != c.want {
				t.Errorf("incidents = %d, want %d", got, c.want)
			}
		})
	}
}

// Only successful permission changes of the captured events fire, off hours.
func TestConditionalTemplatesOnObservedEvents(t *testing.T) {
	captured := observed(t)
	// run stores the captured events again at at.
	run := func(f *fixture, variant string, times int, at time.Time) {
		t.Helper()
		if len(captured[variant]) == 0 {
			t.Fatalf("%s: no captured events", variant)
		}
		for range times {
			for _, e := range captured[variant] {
				f.add(e.category, e.action, e.principal, e.host, !e.failed, at.Add(time.Duration(f.seq)*time.Millisecond))
			}
		}
	}
	for variant, want := range map[string]int{
		"sys.alter_server_role": 1, "sys.near.drop_member": 1, "sys.failed": 0, "brute.bad_password": 0,
	} {
		t.Run("offhours "+variant, func(t *testing.T) {
			f := newFixture(t)
			r := f.activate("offhours", TemplateInputs{})
			run(f, variant, 1, now.Add(-time.Minute))
			f.tick(&recorder{}, now)
			if got := len(f.incidents(r)); got != want {
				t.Errorf("incidents = %d, want %d", got, want)
			}
		})
	}
	t.Run("bfok", func(t *testing.T) {
		f := newFixture(t)
		r := f.activate("bfok", TemplateInputs{})
		bad := captured["brute.bad_password"][0]
		run(f, "brute.bad_password", 5, now.Add(-2*time.Minute))
		f.succeed(bad.principal, bad.host, now.Add(-time.Minute))
		run(f, "sa.login", 1, now.Add(-time.Minute))
		f.tick(&recorder{}, now)
		if incs := f.incidents(r); len(incs) != 1 || !strings.Contains(incs[0].GroupKey, bad.principal) {
			t.Errorf("incidents = %+v", incs)
		}
	})
}

func TestConditionValidation(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	good := []string{"mon"}
	for name, c := range map[string]struct {
		id   string
		in   TemplateInputs
		want string
	}{
		"zero count":   {"bfok", TemplateInputs{AfterFailures: &store.AlarmFailures{WindowSeconds: 1}}, "after_failures count"},
		"zero window":  {"bfok", TemplateInputs{AfterFailures: &store.AlarmFailures{Count: 1}}, "after_failures window_seconds"},
		"long window":  {"bfok", TemplateInputs{AfterFailures: &store.AlarmFailures{Count: 1, WindowSeconds: 86401}}, "after_failures window_seconds"},
		"no days":      {"offhours", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{From: "08:00", To: "18:00"}}, "outside_schedule days"},
		"unknown day":  {"offhours", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{Days: []string{"lunes"}, From: "08:00", To: "18:00"}}, "outside_schedule days"},
		"repeated day": {"offhours", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{Days: []string{"mon", "mon"}, From: "08:00", To: "18:00"}}, "outside_schedule days"},
		"bad from":     {"offhours", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{Days: good, From: "8", To: "18:00"}}, "outside_schedule from"},
		"from 24":      {"offhours", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{Days: good, From: "24:00", To: "18:00"}}, "outside_schedule from"},
		"bad to":       {"offhours", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{Days: good, From: "08:00", To: "24:01"}}, "outside_schedule to"},
		"empty range":  {"offhours", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{Days: good, From: "08:00", To: "08:00"}}, "must differ"},
		"failures not taken": {"offhours", TemplateInputs{AfterFailures: &store.AlarmFailures{Count: 1, WindowSeconds: 1}},
			"does not take after_failures"},
		"schedule not taken": {"bfok", TemplateInputs{OutsideSchedule: &store.AlarmSchedule{Days: good, From: "08:00", To: "18:00"}},
			"does not take outside_schedule"},
	} {
		t.Run(name, func(t *testing.T) {
			rule, err := templateByID(t, c.id).Rule(c.in)
			if err == nil {
				_, err = f.s.CreateRule(ctx, rule, now)
			}
			if !errors.Is(err, store.ErrInvalidAlarmRule) || !strings.Contains(err.Error(), c.want) {
				t.Errorf("err = %v, want %q", err, c.want)
			}
		})
	}
	if rs, _ := f.s.ListRules(ctx); len(rs) != 0 {
		t.Errorf("rules = %+v, want none", rs)
	}
}

func TestConditionalRulesAreStored(t *testing.T) {
	f := newFixture(t)
	f.activate("bfok", TemplateInputs{})
	f.activate("offhours", TemplateInputs{})
	plain := f.rule("log", "", true)
	rs, err := f.s.ListRules(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	for _, r := range rs {
		switch {
		case r.TemplateID == "bfok":
			if r.AfterFailures == nil || *r.AfterFailures != (store.AlarmFailures{Count: 5, WindowSeconds: 300}) || r.OutsideSchedule != nil {
				t.Errorf("bfok = %+v", r)
			}
		case r.TemplateID == "offhours":
			s := r.OutsideSchedule
			if s == nil || !slices.Equal(s.Days, []string{"mon", "tue", "wed", "thu", "fri"}) || s.From != "08:00" || s.To != "18:00" {
				t.Errorf("offhours = %+v", r)
			}
		case r.ID == plain.ID && (r.AfterFailures != nil || r.OutsideSchedule != nil):
			t.Errorf("plain = %+v", r)
		}
	}
}
