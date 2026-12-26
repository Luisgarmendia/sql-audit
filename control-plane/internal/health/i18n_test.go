package health_test

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestEvaluateLangEnglish(t *testing.T) {
	tests := []struct {
		name     string
		audits   []store.AuditHealth
		lastSeen time.Time
		message  string
	}{
		{"no data", nil, evalNow, "no health data"},
		{"offline", nil, evalNow.Add(-6 * time.Minute), "Agent not reporting for 6 min"},
		{"audit disabled", []store.AuditHealth{with(func(a *store.AuditHealth) { a.AuditName = "AuditA"; a.Enabled = ptr(false) })}, evalNow,
			`Audit "AuditA" is disabled`},
		{"audit stopped", []store.AuditHealth{with(func(a *store.AuditHealth) { a.AuditName = "AuditA"; a.StatusDesc = ptr("STOPPED") })}, evalNow,
			`Audit "AuditA" is not started (status STOPPED)`},
		{"read error", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LastErrorCode = ptr(int32(33224)) })}, evalNow,
			"Error reading audit files (code 33224)"},
		{"audit notice", []store.AuditHealth{with(func(a *store.AuditHealth) { a.Notice = "1 unreadable audit record" })}, evalNow,
			"Audit reading notice: 1 unreadable audit record"},
		{"lag", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(1000)) })}, evalNow,
			"No new events for 16 min"},
		{"disk low", []store.AuditHealth{with(func(a *store.AuditHealth) {
			a.DiskFreeBytes = ptr(gb)
			a.DiskTotalBytes = ptr(4 * gb)
		})}, evalNow, "Low disk space: 1.0 GB free (25 %)"},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			r := health.EvaluateLang(i18n.EN, tc.audits, tc.lastSeen, evalNow, nil)
			if len(r.Reasons) == 0 || r.Reasons[0].Message != tc.message {
				t.Fatalf("reasons = %+v, want message %q", r.Reasons, tc.message)
			}
		})
	}
}

func TestEvaluateCoverageLangEnglish(t *testing.T) {
	r := health.EvaluateLang(i18n.EN, []store.AuditHealth{coverageAudit(10*time.Hour, 6*time.Hour)}, evalNow, evalNow, nil)
	got, ok := reasonByCode(r, health.CodeCoverageAtRisk)
	if !ok || got.Message != "Audit coverage: ~10.0 h; the agent is lagging 6.0 h (risk of losing events before reading them)" {
		t.Fatalf("at risk message = %q %v", got.Message, ok)
	}
	r = health.EvaluateLang(i18n.EN, []store.AuditHealth{coverageAudit(10*time.Hour, 10*time.Hour)}, evalNow, evalNow, nil)
	got, ok = reasonByCode(r, health.CodeCoverageExceeded)
	if !ok || got.Message != "Audit coverage: ~10.0 h; the agent is lagging 10.0 h (audit files may be rolling over and being lost)" {
		t.Fatalf("exceeded message = %q %v", got.Message, ok)
	}
}

func TestDriftLangEnglish(t *testing.T) {
	const cats = "login,admin"
	tests := []struct {
		name    string
		mutate  func(s *store.SpecState)
		message string
	}{
		{name: "missing group", mutate: func(s *store.SpecState) {
			for i, g := range s.ServerSpecs[0].ActionGroups {
				if g == "SUCCESSFUL_LOGIN_GROUP" {
					s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups[:i], s.ServerSpecs[0].ActionGroups[i+1:]...)
					break
				}
			}
		}, message: "Missing group SUCCESSFUL_LOGIN_GROUP in the server specification"},
		{name: "server spec disabled", mutate: func(s *store.SpecState) { s.ServerSpecs[0].Enabled = false },
			message: "Specification SqlAuditPlatform_Server is disabled"},
		{name: "server spec missing", mutate: func(s *store.SpecState) { s.ServerSpecs = nil },
			message: "Missing specification SqlAuditPlatform_Server"},
		{name: "xp_cmdshell spec missing", mutate: func(s *store.SpecState) { s.DatabaseSpecs = nil },
			message: "Missing xp_cmdshell specification in master (reported specifications: none)"},
		{name: "xp_cmdshell spec missing lists reported specs", mutate: func(s *store.SpecState) {
			s.DatabaseSpecs = []store.DatabaseSpec{{Database: "evodb", Name: "SqlAuditPlatform_DB", Enabled: true}}
		}, message: "Missing xp_cmdshell specification in master (reported specifications: SqlAuditPlatform_DB in evodb)"},
		{name: "xp_cmdshell detail missing", mutate: func(s *store.SpecState) {
			s.DatabaseSpecs[0].Details = []store.SpecDetail{{ActionName: "SELECT", Class: "OBJECT", Schema: "dbo", Object: "orders"}}
		}, message: "The xp_cmdshell specification in master does not report EXECUTE on sys.xp_cmdshell"},
		{name: "db spec disabled", mutate: func(s *store.SpecState) {
			s.DatabaseSpecs = append(s.DatabaseSpecs, store.DatabaseSpec{Database: "evodb", Name: "SqlAuditPlatform_DB", Enabled: false})
		}, message: "Specification SqlAuditPlatform_DB is disabled in evodb"},
		{name: "extra group", mutate: func(s *store.SpecState) {
			s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups, "DBCC_GROUP_X")
		}, message: "Extra group DBCC_GROUP_X in the server specification"},
		{name: "config error", mutate: func(s *store.SpecState) {
			c := int32(229)
			s.ConfigErrorCode = &c
			s.ServerSpecs = nil
		}, message: "No permission to verify the configuration"},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			s := fullState(cats)
			tc.mutate(&s)
			now := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
			r := health.EvaluateLang(i18n.EN, []store.AuditHealth{started()}, now, now, &health.SpecInput{Categories: cats, State: s})
			if len(r.Reasons) != 1 || r.Reasons[0].Message != tc.message {
				t.Fatalf("reasons = %+v, want message %q", r.Reasons, tc.message)
			}
		})
	}
}

func TestMonitorEnglishMessages(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
	m := e.monitor("https://audit.example.com/")
	m.Lang = i18n.EN
	e.report(okAudit())
	if err := m.Check(ctx); err != nil {
		t.Fatal(err)
	}
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil {
		t.Fatal(err)
	}
	if e.fake.count() != 1 {
		t.Fatalf("sent = %d, want 1", e.fake.count())
	}
	n := e.fake.sent[0]
	if n.Subject != "Audit health of inst-1: CRITICAL" {
		t.Errorf("subject = %q", n.Subject)
	}
	lines := strings.Join(n.Lines, "\n")
	for _, want := range []string{"Instance: inst-1", "Status: critical", "is disabled"} {
		if !strings.Contains(lines, want) {
			t.Errorf("lines lack %q: %s", want, lines)
		}
	}
	e.advance()
	e.report(okAudit())
	if err := m.Check(ctx); err != nil {
		t.Fatal(err)
	}
	rec := e.fake.sent[1]
	if rec.Subject != "Audit health of inst-1: recovered (OK)" {
		t.Errorf("recovery subject = %q", rec.Subject)
	}
	if got := strings.Join(rec.Lines, "\n"); !strings.Contains(got, "Instance: inst-1") || !strings.Contains(got, "Status: ok (recovered)") {
		t.Errorf("recovery lines = %q", got)
	}
}
