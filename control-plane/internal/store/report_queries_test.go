package store_test

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

var reportSeq uint64

func reportEvent(t *testing.T, s *store.Store, id string, at time.Time, instance, principal, category, action string, success bool, object, database, host, statement string) {
	t.Helper()
	reportSeq++
	e := store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at.Add(time.Second),
		InstanceID: instance, Engine: "sql_server", Category: category, Action: action,
		Principal: principal, Success: success, Severity: "info", SessionID: "s-" + id,
		SequenceNo: reportSeq, Raw: `{}`,
	}
	if database != "" {
		e.DatabaseName = strPtr(database)
	}
	if object != "" {
		e.ObjectName = strPtr(object)
	}
	if host != "" {
		e.ClientHost = strPtr(host)
	}
	if statement != "" {
		e.Statement = strPtr(statement)
	}
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatalf("insert %s: %v", id, err)
	}
}

func seedReportEvents(t *testing.T) *store.Store {
	t.Helper()
	s, _ := openTemp(t)
	day := func(d, h int) time.Time { return time.Date(2026, 2, d, h, 0, 0, 0, time.UTC) }
	// Previous period (Jan 30 - Feb 2) for the comparison.
	reportEvent(t, s, "prev1", time.Date(2026, 1, 31, 8, 0, 0, 0, time.UTC), "i1", "alice", "login", "LOGIN_SUCCESS", true, "", "db1", "h1", "")
	// Range: Feb 2 - Feb 5.
	reportEvent(t, s, "a1", day(2, 9), "i1", "alice", "login", "LOGIN_SUCCESS", true, "", "db1", "h1", "")
	reportEvent(t, s, "a2", day(2, 9).Add(time.Minute), "i1", "alice", "login", "LOGIN_FAILED", false, "", "db1", "h1", "")
	reportEvent(t, s, "a3", day(2, 10), "i1", "alice", "ddl", "CREATE_TABLE", true, "dbo.T1", "db1", "h2", "")
	reportEvent(t, s, "a4", day(3, 11), "i2", "alice", "permission", "GRANT", true, "dbo.T2", "db2", "h2", "")
	reportEvent(t, s, "a5", day(3, 12), "i1", "bob", "login", "LOGIN_FAILED", false, "", "db1", "h3", "")
	reportEvent(t, s, "a6", day(4, 3), "i2", "alice", "admin", "ADD_LOGIN", true, "", "", "h3", "")
	reportEvent(t, s, "a7", day(2, 13), "i1", "alicia", "dml", "SELECT", true, "dbo.T1", "db1", "h1", "")
	// Outside the range.
	reportEvent(t, s, "old", time.Date(2026, 1, 1, 9, 0, 0, 0, time.UTC), "i1", "alice", "login", "LOGIN_SUCCESS", true, "", "db1", "h1", "")
	return s
}

func TestReportPrincipalAndInstance(t *testing.T) {
	s := seedReportEvents(t)
	ctx := context.Background()
	from := time.Date(2026, 2, 2, 0, 0, 0, 0, time.UTC)
	to := time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)

	rep, err := s.ReportPrincipal(ctx, store.ReportPrincipalParams{Principal: "alice", From: from, To: to})
	if err != nil {
		t.Fatalf("principal report: %v", err)
	}
	if rep.Summary.Total != 5 {
		t.Fatalf("total = %d, want 5", rep.Summary.Total)
	}
	wantCat := map[string]int64{"login": 2, "ddl": 1, "permission": 1, "admin": 1, "dml": 0}
	for k, v := range wantCat {
		if rep.Summary.ByCategory[k] != v {
			t.Errorf("category %s = %d, want %d", k, rep.Summary.ByCategory[k], v)
		}
	}
	if rep.Summary.SuccessfulLogins != 1 || rep.Summary.FailedLogins != 1 || rep.Summary.Failed != 1 {
		t.Fatalf("logins = %d ok / %d failed / %d failed events", rep.Summary.SuccessfulLogins, rep.Summary.FailedLogins, rep.Summary.Failed)
	}
	if rep.Summary.DDL != 1 || rep.Summary.Permission != 1 || rep.Summary.Admin != 1 {
		t.Fatalf("ddl/permission/admin = %d/%d/%d", rep.Summary.DDL, rep.Summary.Permission, rep.Summary.Admin)
	}
	if !rep.Summary.FirstSeen.Equal(time.Date(2026, 2, 2, 9, 0, 0, 0, time.UTC)) ||
		!rep.Summary.LastSeen.Equal(time.Date(2026, 2, 4, 3, 0, 0, 0, time.UTC)) {
		t.Fatalf("first/last = %v / %v", rep.Summary.FirstSeen, rep.Summary.LastSeen)
	}
	if len(rep.TopActions) == 0 || rep.TopActions[0].Value != "ADD_LOGIN" && rep.TopActions[0].Value != "CREATE_TABLE" && rep.TopActions[0].Value != "GRANT" && rep.TopActions[0].Value != "LOGIN_FAILED" && rep.TopActions[0].Value != "LOGIN_SUCCESS" {
		t.Fatalf("top actions = %+v", rep.TopActions)
	}
	if len(rep.ByInstance) != 2 || rep.ByInstance[0].InstanceID != "i1" || rep.ByInstance[0].Events != 3 || rep.ByInstance[1].InstanceID != "i2" || rep.ByInstance[1].Events != 2 {
		t.Fatalf("by instance = %+v", rep.ByInstance)
	}
	if len(rep.Trends.Day) != 3 {
		t.Fatalf("day series = %+v, want 3 buckets", rep.Trends.Day)
	}
	for _, p := range rep.Trends.Day {
		switch p.Start.Day() {
		case 2:
			if p.Total != 3 {
				t.Errorf("day 2 total = %d, want 3", p.Total)
			}
		case 3:
			if p.Total != 1 {
				t.Errorf("day 3 total = %d, want 1", p.Total)
			}
		case 4:
			if p.Total != 1 {
				t.Errorf("day 4 total = %d, want 1", p.Total)
			}
		}
	}
	if len(rep.Trends.Hour) != 4 {
		t.Fatalf("hour series = %+v, want 4 buckets", rep.Trends.Hour)
	}
	if rep.Trends.Previous.Total != 1 || rep.Trends.Previous.ByCategory["login"] != 1 {
		t.Fatalf("previous = %+v", rep.Trends.Previous)
	}
	if rep.Trends.ChangePercent["total"] == nil || *rep.Trends.ChangePercent["total"] != 400 {
		t.Fatalf("total change = %v, want 400", rep.Trends.ChangePercent["total"])
	}
	if rep.Trends.ChangePercent["ddl"] != nil {
		t.Fatalf("ddl change = %v, want nil (no previous ddl)", *rep.Trends.ChangePercent["ddl"])
	}

	// A glob uses the Noise rules and is case-insensitive for ASCII.
	glob, err := s.ReportPrincipal(ctx, store.ReportPrincipalParams{Principal: "ali*", From: from, To: to})
	if err != nil {
		t.Fatalf("glob report: %v", err)
	}
	if glob.Summary.Total != 6 {
		t.Fatalf("glob total = %d, want 6", glob.Summary.Total)
	}

	scoped, err := s.ReportPrincipal(ctx, store.ReportPrincipalParams{Principal: "alice", InstanceID: "i1", From: from, To: to})
	if err != nil {
		t.Fatalf("instance-scoped principal report: %v", err)
	}
	if scoped.Summary.Total != 3 || len(scoped.ByInstance) != 1 || scoped.ByInstance[0].InstanceID != "i1" {
		t.Fatalf("scoped report = total %d by instance %+v", scoped.Summary.Total, scoped.ByInstance)
	}

	inst, err := s.ReportInstance(ctx, store.ReportInstanceParams{InstanceID: "i1", From: from, To: to})
	if err != nil {
		t.Fatalf("instance report: %v", err)
	}
	if inst.Summary.Total != 5 || inst.Summary.Failed != 2 {
		t.Fatalf("instance total/failed = %d/%d, want 5/2", inst.Summary.Total, inst.Summary.Failed)
	}
	if len(inst.TopPrincipals) != 3 || inst.TopPrincipals[0].Value != "alice" || inst.TopPrincipals[0].Count != 3 {
		t.Fatalf("top principals = %+v", inst.TopPrincipals)
	}
	if len(inst.TopFailedPrincipals) != 2 {
		t.Fatalf("top failed principals = %+v", inst.TopFailedPrincipals)
	}
	if len(inst.Trends.Day) != 2 {
		t.Fatalf("instance day series = %+v", inst.Trends.Day)
	}
}

func TestReportRiskPresets(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	from := time.Date(2026, 2, 2, 0, 0, 0, 0, time.UTC)
	to := from.Add(7 * 24 * time.Hour)
	at := func(day, h, m int) time.Time { return time.Date(2026, 2, day, h, m, 0, 0, time.UTC) }

	// brute force: failures then a success inside 5 minutes, and negatives.
	reportEvent(t, s, "bf-f1", at(2, 10, 0), "i1", "victim", "login", "LOGIN_FAILED", false, "", "", "10.0.0.9", "")
	reportEvent(t, s, "bf-f2", at(2, 10, 2), "i1", "victim", "login", "LOGIN_FAILED", false, "", "", "10.0.0.9", "")
	reportEvent(t, s, "bf-ok", at(2, 10, 4), "i1", "victim", "login", "LOGIN_SUCCESS", true, "", "", "10.0.0.9", "")
	reportEvent(t, s, "bf-late-f", at(2, 10, 10), "i1", "victim", "login", "LOGIN_FAILED", false, "", "", "10.0.0.9", "")
	reportEvent(t, s, "bf-late-ok", at(2, 10, 20), "i1", "victim", "login", "LOGIN_SUCCESS", true, "", "", "10.0.0.9", "")
	reportEvent(t, s, "bf-other-host", at(2, 10, 21), "i1", "victim", "login", "LOGIN_SUCCESS", true, "", "", "10.0.0.8", "")
	// off hours: Monday 13:00 UTC is 07:00 in UTC-6 (outside), 13:00 UTC is inside.
	reportEvent(t, s, "oh-off", time.Date(2026, 2, 2, 13, 0, 0, 0, time.UTC), "i1", "alice", "permission", "GRANT", true, "dbo.T", "db1", "h", "")
	reportEvent(t, s, "oh-in", time.Date(2026, 2, 2, 15, 0, 0, 0, time.UTC), "i1", "alice", "admin", "ADD_LOGIN", true, "", "", "h", "")
	reportEvent(t, s, "oh-weekend", time.Date(2026, 2, 7, 9, 0, 0, 0, time.UTC), "i1", "alice", "permission", "GRANT", true, "dbo.T", "db1", "h", "")
	// ddl by non-DBA.
	reportEvent(t, s, "ddl-alice", at(3, 9, 0), "i1", "alice", "ddl", "CREATE_TABLE", true, "dbo.A", "db1", "h", "")
	reportEvent(t, s, "ddl-dba", at(3, 9, 1), "i1", "dba1", "ddl", "CREATE_TABLE", true, "dbo.B", "db1", "h", "")
	reportEvent(t, s, "ddl-dba-case", at(3, 9, 2), "i1", "DBA1", "ddl", "CREATE_TABLE", true, "dbo.C", "db1", "h", "")
	// xp_cmdshell.
	reportEvent(t, s, "xp-stmt", at(4, 9, 0), "i1", "alice", "admin", "EXEC", true, "", "db1", "h", "exec xp_cmdshell 'dir'")
	reportEvent(t, s, "xp-action", at(4, 9, 1), "i1", "alice", "admin", "xp_cmdshell", true, "", "db1", "h", "")
	reportEvent(t, s, "xp-none", at(4, 9, 2), "i1", "alice", "admin", "ADD_LOGIN", true, "", "db1", "h", "select 1")
	// sensitive inventory and first accesses.
	if err := s.ReplaceInventory(ctx, "i1", "db1", []store.InventoryTable{{
		SchemaName: "dbo", TableName: "Sensitive",
		Columns: []store.InventoryColumn{{Name: "ssn", Ordinal: 1, DataType: "varchar", SensitivityLabel: "PII"}},
	}}, at(5, 0, 0)); err != nil {
		t.Fatalf("inventory: %v", err)
	}
	reportEvent(t, s, "sens-a1", at(5, 9, 0), "i1", "alice", "dml", "SELECT", true, "dbo.Sensitive", "db1", "h", "")
	reportEvent(t, s, "sens-a2", at(5, 10, 0), "i1", "alice", "dml", "SELECT", true, "dbo.Sensitive", "db1", "h", "")
	reportEvent(t, s, "sens-b1", at(5, 11, 0), "i1", "bob", "dml", "SELECT", true, "dbo.Sensitive", "db1", "h", "")
	reportEvent(t, s, "sens-none", at(5, 12, 0), "i1", "bob", "dml", "SELECT", true, "dbo.Public", "db1", "h", "")

	loc := time.FixedZone("UTC-6", -6*3600)
	tests := []struct {
		name      string
		preset    string
		location  *time.Location
		dba       []string
		wantTotal int
		wantIDs   []string
		reasonHas string
	}{
		{"brute force success within five minutes", "brute_force_success", nil, nil, 1, []string{"bf-ok"}, "2 failed"},
		{"off hours uses the configured timezone", "off_hours_permission_change", loc, nil, 5, nil, "Mon-Fri 08:00-18:00"},
		{"off hours in UTC", "off_hours_permission_change", time.UTC, nil, 1, nil, "Mon-Fri 08:00-18:00"},
		{"ddl by non dba", "ddl_by_non_dba", nil, []string{"dba1"}, 1, []string{"ddl-alice"}, "non-DBA"},
		{"ddl without allowlist", "ddl_by_non_dba", nil, nil, 3, nil, "non-DBA"},
		{"first access sensitive", "first_access_sensitive", nil, nil, 2, []string{"sens-a1", "sens-b1"}, "sensitive"},
		{"xp cmdshell", "xp_cmdshell_use", nil, nil, 2, nil, "xp_cmdshell"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			rep, err := s.ReportRisk(ctx, store.ReportRiskParams{
				Preset: tt.preset, From: from, To: to, Location: tt.location, DBAPrincipals: tt.dba,
			})
			if err != nil {
				t.Fatalf("risk: %v", err)
			}
			if rep.Total != tt.wantTotal {
				t.Fatalf("total = %d, want %d (rows %+v)", rep.Total, tt.wantTotal, rep.Rows)
			}
			if rep.Limit != store.ReportRiskLimit {
				t.Fatalf("limit = %d, want %d", rep.Limit, store.ReportRiskLimit)
			}
			if tt.wantIDs != nil {
				got := make([]string, len(rep.Rows))
				for i, r := range rep.Rows {
					got[i] = r.EventID
				}
				if len(got) != len(tt.wantIDs) {
					t.Fatalf("ids = %v, want %v", got, tt.wantIDs)
				}
				for _, want := range tt.wantIDs {
					found := false
					for _, g := range got {
						found = found || g == want
					}
					if !found {
						t.Fatalf("ids = %v, missing %s", got, want)
					}
				}
			}
			if len(rep.Rows) > 0 && !strings.Contains(rep.Rows[0].Reason, tt.reasonHas) {
				t.Fatalf("reason = %q, want it to contain %q", rep.Rows[0].Reason, tt.reasonHas)
			}
		})
	}

	// The latest decision of the preset is attached to the report.
	if _, err := s.CreateReportDecision(ctx, store.ReportDecision{Scope: "risk", Subject: "xp_cmdshell_use", Status: "requiere_accion", Comment: "check", Author: "admin"}); err != nil {
		t.Fatal(err)
	}
	rep, err := s.ReportRisk(ctx, store.ReportRiskParams{Preset: "xp_cmdshell_use", From: from, To: to})
	if err != nil {
		t.Fatal(err)
	}
	if rep.LatestDecision == nil || rep.LatestDecision.Status != "requiere_accion" {
		t.Fatalf("latest decision = %+v", rep.LatestDecision)
	}
}

func TestReportsIncludeLatestDecision(t *testing.T) {
	s := seedReportEvents(t)
	ctx := context.Background()
	from := time.Date(2026, 2, 2, 0, 0, 0, 0, time.UTC)
	to := time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)
	if _, err := s.CreateReportDecision(ctx, store.ReportDecision{Scope: "principal", Subject: "alice", Status: "justificado", Comment: "known", Author: "admin"}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.CreateReportDecision(ctx, store.ReportDecision{Scope: "instance", Subject: "i1", Status: "requiere_accion", Comment: "check", Author: "admin"}); err != nil {
		t.Fatal(err)
	}
	rep, err := s.ReportPrincipal(ctx, store.ReportPrincipalParams{Principal: "alice", From: from, To: to})
	if err != nil || rep.LatestDecision == nil || rep.LatestDecision.Status != "justificado" {
		t.Fatalf("principal latest = %+v, %v", rep.LatestDecision, err)
	}
	inst, err := s.ReportInstance(ctx, store.ReportInstanceParams{InstanceID: "i1", From: from, To: to})
	if err != nil || inst.LatestDecision == nil || inst.LatestDecision.Status != "requiere_accion" {
		t.Fatalf("instance latest = %+v, %v", inst.LatestDecision, err)
	}
}

func TestReportBruteForceSuccessUsesUpFailures(t *testing.T) {
	s, _ := openTemp(t)
	t0 := time.Date(2026, 2, 2, 10, 0, 0, 0, time.UTC)
	login := func(id string, after time.Duration, ok bool) {
		action := "LOGIN_FAILED"
		if ok {
			action = "LOGIN_SUCCESS"
		}
		reportEvent(t, s, id, t0.Add(after), "i1", "victim", "login", action, ok, "", "", "h", "")
	}
	login("f1", 0, false)
	login("ok1", time.Minute, true)
	login("ok2", 2*time.Minute, true)
	login("f2", 3*time.Minute, false)
	login("ok3", 4*time.Minute, true)
	rep, err := s.ReportRisk(context.Background(), store.ReportRiskParams{Preset: "brute_force_success", From: t0, To: t0.Add(time.Hour)})
	if err != nil {
		t.Fatal(err)
	}
	if rep.Total != 2 || len(rep.Rows) != 2 || rep.Rows[0].EventID != "ok3" || rep.Rows[1].EventID != "ok1" ||
		rep.Rows[0].Reason != "1 failed login(s) within 5 minutes before" {
		t.Fatalf("rows = %+v (total %d)", rep.Rows, rep.Total)
	}
}

// The agent reports logouts in the login category: one neither uses up the
// failures nor counts as the successful login.
func TestReportBruteForceIgnoresLogouts(t *testing.T) {
	s, _ := openTemp(t)
	t0 := time.Date(2026, 2, 2, 10, 0, 0, 0, time.UTC)
	reportEvent(t, s, "f1", t0, "i1", "victim", "login", "LOGIN_FAILED", false, "", "", "h", "")
	reportEvent(t, s, "out", t0.Add(time.Minute), "i1", "victim", "login", "LOGOUT", true, "", "", "h", "")
	reportEvent(t, s, "ok", t0.Add(2*time.Minute), "i1", "victim", "login", "LOGIN_SUCCEEDED", true, "", "", "h", "")
	rep, err := s.ReportRisk(context.Background(), store.ReportRiskParams{Preset: "brute_force_success", From: t0, To: t0.Add(time.Hour)})
	if err != nil {
		t.Fatal(err)
	}
	if rep.Total != 1 || len(rep.Rows) != 1 || rep.Rows[0].EventID != "ok" {
		t.Fatalf("rows = %+v (total %d)", rep.Rows, rep.Total)
	}
}
