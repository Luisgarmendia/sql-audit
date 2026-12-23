package rules

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// SQL Server logins ignore case: varying it must not hide an attack. The
// incident shows a name as it was recorded.
func TestLoginNamesIgnoreCase(t *testing.T) {
	ctx := context.Background()
	m := func(n int) time.Time { return now.Add(time.Duration(n) * time.Minute) }
	listed := func(t *testing.T, f *fixture, r store.AlarmRule, inc store.Incident) int {
		t.Helper()
		from, to := store.IncidentRange(inc, r, m(60))
		_, total, err := f.s.IncidentEvents(ctx, store.IncidentScope{Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey,
			From: from, To: to}, 100, 0)
		if err != nil {
			t.Fatal(err)
		}
		return total
	}

	t.Run("bfok", func(t *testing.T) {
		f := newFixture(t)
		r, rec := f.activate("bfok", TemplateInputs{}), &recorder{}
		f.fails("Admin", "HOST1", 5, m(-2))
		f.succeed("admin", "host1", m(-1))
		f.tick(rec, m(0))
		f.expect(r, rec, 1, 1, "first attack")
		if key := f.incidents(r)[0].GroupKey; key != `{"principal":"admin","client_host":"host1"}` {
			t.Errorf("group key = %s", key)
		}
		// a second attack, spelled otherwise, updates the same incident
		f.fails("aDmin", "Host1", 5, m(1))
		f.succeed("ADMIN", "Host1", m(1).Add(time.Second))
		f.tick(rec, m(2))
		f.expect(r, rec, 1, 1, "same incident")
		inc := f.incidents(r)[0]
		if inc.EventCount != 2 || listed(t, f, r, inc) != 2 {
			t.Errorf("incident = %+v, listed %d", inc, listed(t, f, r, inc))
		}
		f.resolveActive(r, m(3))
		f.fails("Admin", "host1", 5, m(4))
		f.succeed("Admin", "host1", m(4).Add(time.Second))
		f.tick(rec, m(5))
		f.expect(r, rec, 2, 2, "after resolving")
		if inc := f.incidents(r)[0]; inc.EventCount != 1 || listed(t, f, r, inc) != 1 {
			t.Errorf("new incident = %+v", inc)
		}
	})

	for id, c := range map[string]struct {
		action string
		n      int
	}{"brute": {"LOGIN_FAILED", 5}, "denied": {"SELECT", 20}} {
		t.Run(id, func(t *testing.T) {
			f := newFixture(t)
			r, rec := f.activate(id, TemplateInputs{}), &recorder{}
			plain := r
			plain.ID, plain.TemplateID, plain.Name = "", "", "mine"
			plain, err := f.s.CreateRule(ctx, plain, now)
			if err != nil {
				t.Fatal(err)
			}
			for i := range c.n {
				f.add("login", c.action, []string{"Admin", "admin"}[i%2], "h", false, m(-9).Add(time.Duration(i)*time.Second))
			}
			f.tick(rec, m(0))
			if len(f.incidents(plain)) != 0 {
				t.Errorf("a rule without the template changed: %+v", f.incidents(plain))
			}
			incs := f.incidents(r)
			if len(incs) != 1 || incs[0].EventCount != c.n || listed(t, f, r, incs[0]) != c.n ||
				!(strings.Contains(incs[0].GroupKey, `"Admin"`) || strings.Contains(incs[0].GroupKey, `"admin"`)) {
				t.Fatalf("incidents = %+v", incs)
			}
			// the first spelling leaves the window: still the same incident
			for i := range c.n {
				f.add("login", c.action, "ADMIN", "h", false, m(5).Add(time.Duration(i)*time.Second))
			}
			f.tick(rec, m(6))
			f.tick(rec, m(12))
			if got := f.incidents(r); len(got) != 1 || got[0].GroupKey != incs[0].GroupKey {
				t.Fatalf("incidents = %+v", got)
			}
			// resolved and still breaching: continued, not reopened
			f.resolveActive(r, m(13))
			f.add("login", c.action, "aDMIN", "h", false, m(13))
			f.tick(rec, m(14))
			if got := f.incidents(r); len(got) != 1 {
				t.Fatalf("after resolving = %+v", got)
			}
			p, err := f.s.PreviewAlarmRule(ctx, r, "1h", m(14))
			if err != nil || len(p.Groups) != 1 || p.BreachingGroups != 1 {
				t.Errorf("preview = %+v, %v", p.Groups, err)
			}
		})
	}
}
