package rules

import (
	"context"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// An unreadable record arrives as UNREADABLE_RECORD with success true. Rules
// about permissions, audit changes and logins still alert on it; rules about
// failures never count it.
func TestUnreadableRecords(t *testing.T) {
	at := now.Add(-time.Minute)
	for name, c := range map[string]struct {
		template string
		category string
		want     int
	}{
		"privileged login":          {"sa", "login", 1},
		"permission change":         {"login", "permission", 0}, // needs its statement
		"unrelated category":        {"sa", "dml", 0},
		"rule about drops":          {"drop", "ddl", 0},
		"rule about failed logins":  {"brute", "login", 0},
		"rule about any failure":    {"denied", "login", 0},
		"permission outside hours":  {"offhours", "permission", 1},
		"login rule, wrong account": {"sa", "login", 0},
	} {
		t.Run(name, func(t *testing.T) {
			f := newFixture(t)
			one := 1
			in := TemplateInputs{}
			if c.template == "brute" || c.template == "denied" {
				in.Threshold = &one
			}
			if c.template == "offhours" {
				in.OutsideSchedule = &store.AlarmSchedule{Days: []string{"mon"}, From: "00:00", To: "00:01"}
			}
			f.activate(c.template, in)
			principal := "sa"
			if name == "login rule, wrong account" {
				principal = "bob"
			}
			f.add(c.category, "UNREADABLE_RECORD", principal, "h1", true, at)
			rec := &recorder{}
			f.tick(rec, now)
			f.tick(rec, now)
			if rec.count() != c.want || (c.want == 1 && rec.ns[0].EventCount != 1) {
				t.Fatalf("notifications = %d, want %d", rec.count(), c.want)
			}
		})
	}
}

func TestUnreadableRecordsCountWithReadableOnes(t *testing.T) {
	f := newFixture(t)
	three := 3
	f.activate("sa", TemplateInputs{Threshold: &three})
	f.succeed("sa", "h1", now.Add(-3*time.Second))
	f.succeed("sa", "h1", now.Add(-2*time.Second))
	f.add("login", "UNREADABLE_RECORD", "sa", "h1", true, now.Add(-time.Second))
	rec := &recorder{}
	f.tick(rec, now)
	if rec.count() != 1 || rec.ns[0].EventCount != 3 {
		t.Fatalf("notifications = %+v", rec.ns)
	}
}

func TestUnreadableLoginAfterFailures(t *testing.T) {
	f := newFixture(t)
	f.activate("bfok", TemplateInputs{})
	f.fails("bob", "h1", 5, now.Add(-time.Minute))
	f.add("login", "UNREADABLE_RECORD", "bob", "h1", true, now.Add(-time.Second))
	rec := &recorder{}
	f.tick(rec, now)
	if rec.count() != 1 {
		t.Fatalf("notifications = %d, want 1", rec.count())
	}
}

// The audit rule tells audit changes by their statement, when that was read.
func TestUnreadableAuditChange(t *testing.T) {
	f := newFixture(t)
	f.activate("audit", TemplateInputs{})
	statement := "ALTER SERVER AUDIT a WITH (STATE = OFF)"
	if err := f.s.Insert(context.Background(), store.Event{ID: "u1", OccurredAt: now.Add(-time.Minute), ReceivedAt: now,
		InstanceID: "i1", Engine: "sql_server", Category: "admin", Action: "UNREADABLE_RECORD", Principal: "bob",
		Success: true, Severity: "info", SequenceNo: 1, Raw: "{}", Statement: &statement}); err != nil {
		t.Fatal(err)
	}
	rec := &recorder{}
	f.tick(rec, now)
	if rec.count() != 1 {
		t.Fatalf("notifications = %d, want 1", rec.count())
	}
}
