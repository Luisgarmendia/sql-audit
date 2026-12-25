package rules

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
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

// observed is a capture of a real SQL Server 2022 audit, read through the
// agent's mapping (see docs/features/alert-catalog): one entry per user action.
func observed(t *testing.T) map[string][]shape {
	t.Helper()
	data, err := os.ReadFile("testdata/sqlserver2022_observed.json")
	if err != nil {
		t.Fatal(err)
	}
	var file struct {
		Variants []struct {
			Name   string
			Events []struct {
				Category, Action, Principal, Object, Application, Statement string
				ClientHost                                                  string `json:"client_host"`
				Success                                                     bool
			}
		}
	}
	if err := json.Unmarshal(data, &file); err != nil {
		t.Fatal(err)
	}
	out := map[string][]shape{}
	for _, v := range file.Variants {
		events := []shape{}
		for _, e := range v.Events {
			events = append(events, shape{category: e.Category, action: e.Action, principal: e.Principal,
				host: e.ClientHost, object: e.Object, app: e.Application, statement: e.Statement, failed: !e.Success})
		}
		out[v.Name] = events
	}
	return out
}

// Every captured action runs against all the single-event templates at once:
// each one must open exactly the expected incident and no other.
func TestCatalogTemplatesOnObservedEvents(t *testing.T) {
	expected := map[string]string{}
	want := func(id string, variants ...string) {
		for _, v := range variants {
			expected[v] = id
		}
	}
	want("sysadmin", "sys.alter_server_role", "sys.sp_addsrvrolemember", "sys.sp_addsrvrolemember_named",
		"sys.lower_spaces", "sys.alter_role_dbowner", "sys.sp_addrolemember")
	want("login", "login.create", "login.create_lower_spaces", "login.create_comment", "login.sp_addlogin",
		"login.disable", "login.enable", "login.check_policy", "login.default_db", "login.default_language",
		"login.sp_defaultdb", "login.rename", "login.password_and_unlock", "login.alter_name_spaces",
		// these four need LOGIN_CHANGE_PASSWORD_GROUP in the audit
		"pwd.reset", "pwd.own", "pwd.sp_password", "pwd.lower_unlock")
	want("audit", "audit.alter_audit_on", "audit.alter_audit_off", "audit.alter_audit_lower",
		"audit.alter_server_spec_on", "audit.alter_server_spec_off", "audit.alter_server_spec_add",
		"audit.alter_db_spec_on", "audit.alter_db_spec_off", "audit.drop_db_spec", "audit.drop_server_spec",
		"audit.drop_audit", "audit.platform_spec_off", "audit.platform_audit_off")
	want("config", "config.reconfigure", "config.reconfigure_override", "config.sys_sp_configure")
	// SQL Server records the duplicate linked server as a successful CREATE
	want("linked", "linked.full", "linked.short", "linked.failed_dup")
	want("ssms", "ssms.plain", "ssms.query")
	want("sa", "sa.login")
	want("xp", "xp.exec")
	want("drop", "drop.table", "drop.table_two", "drop.database")
	want("restore", "restore.backup_db", "restore.backup_log", "restore.restore", "restore.verifyonly",
		"restore.near.headeronly")

	captured := observed(t)
	for v := range expected {
		if len(captured[v]) == 0 {
			t.Errorf("%s: no captured events", v)
		}
	}
	accounts := map[string][]string{"restore": {"backup_svc"}, "ssms": {"probe_app"}}
	for _, variant := range slices.Sorted(maps.Keys(captured)) {
		t.Run(variant, func(t *testing.T) {
			f := newFixture(t)
			ids := map[string]string{}
			for _, id := range []string{"sa", "xp", "sysadmin", "login", "audit", "drop", "config", "restore", "linked", "ssms"} {
				rule, err := templateByID(t, id).Rule(TemplateInputs{Accounts: accounts[id]})
				if err != nil {
					t.Fatal(err)
				}
				created, err := f.s.CreateRule(context.Background(), rule, now)
				if err != nil {
					t.Fatal(err)
				}
				ids[id] = created.ID
			}
			f.shapes(captured[variant])
			if err := engine(f, &recorder{}).Evaluate(context.Background(), now); err != nil {
				t.Fatal(err)
			}
			var fired []string
			for id, ruleID := range ids {
				incs, err := f.s.ListIncidents(context.Background(), ruleID)
				if err != nil {
					t.Fatal(err)
				}
				for range incs {
					fired = append(fired, id)
				}
			}
			slices.Sort(fired)
			if got := strings.Join(fired, ","); got != expected[variant] {
				t.Errorf("incidents = %q, want %q", got, expected[variant])
			}
		})
	}
}

// The counting templates, with one captured action repeated.
func TestCatalogThresholdsOnObservedEvents(t *testing.T) {
	captured := observed(t)
	times := func(variant string, n int) []shape {
		var out []shape
		for range n {
			out = append(out, captured[variant]...)
		}
		return out
	}
	for _, c := range []struct {
		id, variant string
		n, want     int
	}{
		{"brute", "brute.bad_password", 4, 0},
		{"brute", "brute.bad_password", 5, 1},
		{"spray", "brute.unknown_login", 9, 0},
		{"spray", "brute.unknown_login", 10, 1},
		{"denied", "denied.select", 19, 0},
		{"denied", "denied.select", 20, 1},
		// one CREATE TABLE also records ALTER_SCHEMA: it counts once
		{"ddl", "ddl.create_table", 19, 0},
		{"ddl", "ddl.create_table", 20, 1},
	} {
		t.Run(fmt.Sprintf("%s x%d", c.id, c.n), func(t *testing.T) {
			if got := incidentsFor(t, c.id, TemplateInputs{}, times(c.variant, c.n)); got != c.want {
				t.Errorf("%d incidents, want %d", got, c.want)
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

func TestCatalogRuleLanguageDefaultName(t *testing.T) {
	drop := templateByID(t, "drop")
	for _, tc := range []struct {
		name    string
		lang    i18n.Lang
		useRule bool
		want    string
	}{
		{"rule keeps spanish", i18n.ES, true, "Eliminación de tabla o base de datos"},
		{"rule lang spanish", i18n.ES, false, "Eliminación de tabla o base de datos"},
		{"rule lang english", i18n.EN, false, "Table or database dropped"},
		{"rule lang invalid defaults spanish", i18n.Lang("fr"), false, "Eliminación de tabla o base de datos"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var (
				rule store.AlarmRule
				err  error
			)
			if tc.useRule {
				rule, err = drop.Rule(TemplateInputs{})
			} else {
				rule, err = drop.RuleLang(TemplateInputs{}, tc.lang)
			}
			if err != nil {
				t.Fatal(err)
			}
			if rule.Name != tc.want {
				t.Fatalf("name = %q, want %q", rule.Name, tc.want)
			}
		})
	}
	t.Run("explicit name wins in english", func(t *testing.T) {
		rule, err := drop.RuleLang(TemplateInputs{Name: "custom"}, i18n.EN)
		if err != nil {
			t.Fatal(err)
		}
		if rule.Name != "custom" {
			t.Fatalf("name = %q, want custom", rule.Name)
		}
	})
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

func TestCatalogTextsMatchTheScripts(t *testing.T) {
	login := templateByID(t, "login").Explanation
	for lang, text := range map[string]string{"es": login.ES, "en": login.EN} {
		if !strings.Contains(text, "LOGIN_CHANGE_PASSWORD_GROUP") || !strings.Contains(text, "server-spec") {
			t.Errorf("login %s = %q", lang, text)
		}
	}
	if strings.Contains(login.EN, "does not add") || strings.Contains(login.ES, "no agrega") {
		t.Errorf("login still says the script omits the group: %+v", login)
	}
	newhost := templateByID(t, "newhost").Explanation
	if !strings.Contains(newhost.ES, "en un servidor, no se vuelve a avisar en otro") || strings.Contains(newhost.ES, "parejas") {
		t.Errorf("newhost es = %q", newhost.ES)
	}
}
