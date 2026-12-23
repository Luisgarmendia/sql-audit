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

// shape is an event as the agent emits it (agent-core sqlserver_map.rs):
// category and action come from action_id, object is schema.object.
type shape struct {
	category, action, principal, host, object, app, statement string
	failed                                                    bool
	n                                                         int // repetitions, 0 = 1
}

func (f *fixture) shapes(events []shape) {
	f.t.Helper()
	opt := func(v string) *string {
		if v == "" {
			return nil
		}
		return &v
	}
	for _, s := range events {
		for range max(s.n, 1) {
			f.seq++
			at := now.Add(-time.Duration(f.seq) * time.Second)
			err := f.s.Insert(context.Background(), store.Event{
				ID: "s" + time.Duration(f.seq).String(), OccurredAt: at, ReceivedAt: at, InstanceID: "i1",
				Engine: "sql_server", Category: s.category, Action: s.action, Principal: s.principal,
				ClientHost: opt(s.host), ObjectName: opt(s.object), ApplicationName: opt(s.app),
				Statement: opt(s.statement), Success: !s.failed,
				Severity: "info", SessionID: "s", SequenceNo: f.seq, Raw: "{}",
			})
			if err != nil {
				f.t.Fatal(err)
			}
		}
	}
}

func templateByID(t *testing.T, id string) Template {
	t.Helper()
	tpl, ok := FindTemplate(id)
	if !ok {
		t.Fatalf("template %q not found", id)
	}
	return tpl
}

// incidentsFor activates the template and runs the real engine over events.
func incidentsFor(t *testing.T, id string, in TemplateInputs, events []shape) int {
	t.Helper()
	f := newFixture(t)
	rule, err := templateByID(t, id).Rule(in)
	if err != nil {
		t.Fatal(err)
	}
	created, err := f.s.CreateRule(context.Background(), rule, now)
	if err != nil {
		t.Fatal(err)
	}
	f.shapes(events)
	if err := engine(f, &recorder{}).Evaluate(context.Background(), now); err != nil {
		t.Fatal(err)
	}
	incs, err := f.s.ListIncidents(context.Background(), created.ID)
	if err != nil {
		t.Fatal(err)
	}
	return len(incs)
}

func TestCatalogTemplatesFireOnRealEventShapes(t *testing.T) {
	failed := func(principal, host string, n int) shape {
		return shape{category: "login", action: "LOGIN_FAILED", principal: principal, host: host, failed: true, n: n}
	}
	login := func(principal, app string) shape {
		return shape{category: "login", action: "LOGIN_SUCCEEDED", principal: principal, host: "10.0.0.5", app: app}
	}
	stmt := func(category, action, statement string) shape {
		return shape{category: category, action: action, principal: "bob", statement: statement}
	}
	member := func(action, role, statement string) shape {
		return shape{category: "permission", action: action, principal: "bob", object: role, statement: statement}
	}
	ssms := "Microsoft SQL Server Management Studio - Query"
	cases := []struct {
		id       string
		accounts []string
		positive []shape
		negative []shape
	}{
		{id: "brute", positive: []shape{failed("eve", "h1", 5)},
			negative: []shape{failed("eve", "h1", 4), login("eve", "")}},
		{id: "spray", positive: []shape{failed("a", "10.0.0.9", 5), failed("b", "10.0.0.9", 5)},
			negative: []shape{failed("a", "10.0.0.9", 9), failed("b", "10.0.0.8", 1)}},
		{id: "sa", positive: []shape{login("SA", "")},
			negative: []shape{login("sa_reports", ""), failed("sa", "h1", 1)}},
		{id: "xp",
			positive: []shape{{category: "dml", action: "EXECUTE", principal: "bob", object: "sys.xp_cmdshell", statement: "EXEC xp_cmdshell 'dir'"}},
			negative: []shape{
				stmt("admin", "ALTER_SETTINGS", "EXEC sp_configure 'xp_cmdshell', 1"),
				{category: "dml", action: "EXECUTE", principal: "bob", object: "sys.sp_xp_cmdshell_proxy_account"},
			}},
		{id: "sysadmin",
			positive: []shape{member("ADD_MEMBER", "sysadmin", "ALTER SERVER ROLE [sysadmin] ADD MEMBER [eve]")},
			negative: []shape{
				member("ADD_MEMBER", "db_datareader", "ALTER ROLE [db_datareader] ADD MEMBER [sysadmin_ops]"),
				member("DROP_MEMBER", "sysadmin", "ALTER SERVER ROLE [sysadmin] DROP MEMBER [eve]"),
			}},
		{id: "login",
			positive: []shape{stmt("ddl", "CREATE_OBJECT", "CREATE LOGIN [eve] WITH PASSWORD = '******'")},
			negative: []shape{
				stmt("ddl", "CREATE_USER", "CREATE USER [eve] FOR LOGIN [eve]"),
				stmt("dml", "SELECT", "SELECT 'create login'"),
				stmt("ddl", "CREATE_PROCEDURE", "CREATE PROCEDURE p AS CREATE LOGIN x WITH PASSWORD = '******'"),
			}},
		{id: "audit",
			positive: []shape{stmt("ddl", "ALTER_OBJECT", "ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = OFF)")},
			negative: []shape{
				stmt("ddl", "ALTER_OBJECT", "ALTER SERVER ROLE [auditors] ADD MEMBER [eve]"),
				stmt("dml", "SELECT", "SELECT * FROM sys.server_audits -- server audit"),
			}},
		{id: "drop",
			positive: []shape{stmt("ddl", "DROP_TABLE", "DROP TABLE dbo.t")},
			negative: []shape{
				stmt("ddl", "DROP_VIEW", "DROP VIEW dbo.drop_table"),
				stmt("ddl", "ALTER_TABLE", "ALTER TABLE dbo.t DROP COLUMN c"),
			}},
		{id: "ddl", positive: []shape{{category: "ddl", action: "CREATE_TABLE", principal: "bob", n: 20}},
			negative: []shape{
				{category: "ddl", action: "CREATE_TABLE", principal: "bob", n: 19},
				stmt("dml", "SELECT", "SELECT 1"),
			}},
		{id: "config",
			positive: []shape{stmt("admin", "ALTER_SERVER_STATE", "RECONFIGURE WITH OVERRIDE")},
			negative: []shape{
				stmt("dml", "SELECT", "SELECT 'sp_configure'"),
				stmt("admin", "DBCC", "DBCC CHECKDB"),
			}},
		{id: "restore", accounts: []string{`DOM\backup`},
			positive: []shape{{category: "admin", action: "BACKUP", principal: "eve"}},
			negative: []shape{
				{category: "admin", action: "BACKUP", principal: `dom\BACKUP`},
				{category: "admin", action: "CHECKPOINT", principal: "eve"},
			}},
		{id: "linked",
			positive: []shape{stmt("ddl", "CREATE_OBJECT", "EXEC master.dbo.sp_addlinkedserver @server = N'X'")},
			negative: []shape{
				stmt("ddl", "DROP_OBJECT", "EXEC sp_dropserver 'X'"),
				stmt("dml", "SELECT", "SELECT 'sp_addlinkedserver'"),
			}},
		{id: "denied", positive: []shape{{category: "dml", action: "SELECT", principal: "bob", failed: true, n: 20}},
			negative: []shape{
				{category: "dml", action: "SELECT", principal: "bob", failed: true, n: 19},
				stmt("dml", "SELECT", "SELECT 1"),
			}},
		{id: "ssms", accounts: []string{"app_web"},
			positive: []shape{login("App_Web", ssms)},
			negative: []shape{login("app_web", ".Net SqlClient Data Provider"), login("dba", ssms)}},
	}
	var ids []string
	for _, c := range cases {
		ids = append(ids, c.id)
		t.Run(c.id, func(t *testing.T) {
			in := TemplateInputs{Accounts: c.accounts}
			if got := incidentsFor(t, c.id, in, c.positive); got != 1 {
				t.Errorf("positive: %d incidents, want 1", got)
			}
			if got := incidentsFor(t, c.id, in, c.negative); got != 0 {
				t.Errorf("near miss: %d incidents, want 0", got)
			}
		})
	}
	var catalog []string
	for _, tpl := range Catalog() {
		catalog = append(catalog, tpl.ID)
	}
	if !slices.Equal(catalog, ids) {
		t.Errorf("catalog = %v, want %v", catalog, ids)
	}
}

func TestCatalogVariants(t *testing.T) {
	ev := func(category, action, statement string) []shape {
		return []shape{{category: category, action: action, principal: "bob", statement: statement}}
	}
	for name, c := range map[string]struct {
		id     string
		events []shape
	}{
		"drop database":   {"drop", ev("ddl", "DROP_DATABASE", "DROP DATABASE x")},
		"alter login":     {"login", ev("permission", "CHANGE_PASSWORD", "ALTER LOGIN [a] WITH PASSWORD = '******'")},
		"drop audit spec": {"audit", ev("ddl", "DROP_OBJECT", "DROP DATABASE AUDIT SPECIFICATION [s]")},
		"sp_configure":    {"config", ev("admin", "ALTER_SETTINGS", "EXEC sp_configure 'clr enabled', 1")},
		"restore":         {"restore", ev("admin", "RESTORE", "RESTORE DATABASE x")},
		"log backup":      {"restore", ev("admin", "BACKUP_LOG", "BACKUP LOG x")},
		"db_owner":        {"sysadmin", []shape{{category: "permission", action: "ADD_MEMBER", object: "db_owner"}}},
		"securityadmin":   {"sysadmin", []shape{{category: "permission", action: "ADD_MEMBER", object: "securityadmin"}}},
	} {
		t.Run(name, func(t *testing.T) {
			var in TemplateInputs
			if c.id == "restore" {
				in.Accounts = []string{"svc"}
			}
			if got := incidentsFor(t, c.id, in, c.events); got != 1 {
				t.Errorf("%d incidents, want 1", got)
			}
		})
	}
}

func TestCatalogInputs(t *testing.T) {
	two, hour := 2, 3600
	rule, err := templateByID(t, "drop").Rule(TemplateInputs{Name: "mine", Threshold: &two, WindowSeconds: &hour,
		SilenceMinutes: 15, ExcludePrincipals: []string{" Deploy "}})
	if err != nil {
		t.Fatal(err)
	}
	if rule.Name != "mine" || rule.Threshold != 2 || rule.WindowSeconds != 3600 || rule.SilenceMinutes != 15 ||
		!rule.Enabled || rule.TemplateID != "drop" {
		t.Errorf("rule = %+v", rule)
	}
	drop := []shape{{category: "ddl", action: "DROP_TABLE", principal: "deploy"}}
	if got := incidentsFor(t, "drop", TemplateInputs{ExcludePrincipals: []string{"Deploy"}}, drop); got != 0 {
		t.Errorf("excluded principal fired %d incidents", got)
	}
	// A later build must not see one activation's changes in the catalog.
	if templateByID(t, "drop").Filter.Principal != nil {
		t.Error("inputs leaked into the catalog")
	}
	for name, c := range map[string]struct {
		id   string
		in   TemplateInputs
		want string
	}{
		"restore without list": {"restore", TemplateInputs{}, "accounts is required"},
		"ssms without list":    {"ssms", TemplateInputs{Accounts: []string{}}, "accounts is required"},
		"blank account":        {"ssms", TemplateInputs{Accounts: []string{"  "}}, "must not be empty"},
		"list not taken":       {"drop", TemplateInputs{Accounts: []string{"a"}}, "does not take accounts"},
		"exclusion not taken":  {"ssms", TemplateInputs{Accounts: []string{"a"}, ExcludePrincipals: []string{"b"}}, "does not take exclude_principals"},
	} {
		t.Run(name, func(t *testing.T) {
			_, err := templateByID(t, c.id).Rule(c.in)
			if !errors.Is(err, store.ErrInvalidAlarmRule) || !strings.Contains(err.Error(), c.want) {
				t.Errorf("err = %v, want %q", err, c.want)
			}
		})
	}
}

func TestCatalogTexts(t *testing.T) {
	for _, tpl := range Catalog() {
		if tpl.Name.ES == "" || tpl.Name.EN == "" || tpl.Explanation.ES == "" || tpl.Explanation.EN == "" || tpl.Severity == "" {
			t.Errorf("%s: incomplete texts", tpl.ID)
		}
	}
	spray := templateByID(t, "spray").Explanation
	if !strings.Contains(spray.EN, "not distinct users") || !strings.Contains(spray.ES, "no usuarios distintos") {
		t.Errorf("spray explanation must say it counts failures: %+v", spray)
	}
}
