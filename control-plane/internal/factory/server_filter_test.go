package factory

import (
	"regexp"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/store"
)

func exRule(scope, inst, field, pattern string, enabled bool) store.ExclusionRule {
	r := store.ExclusionRule{Scope: scope, Field: field, Pattern: pattern, Enabled: enabled}
	if inst != "" {
		r.InstanceID = &inst
	}
	return r
}

func genWith(t *testing.T, params map[string]string, rules ...store.ExclusionRule) string {
	t.Helper()
	out, err := GenerateScriptWithExclusions(scriptInst(), "server-audit", params, scriptNow, rules)
	if err != nil {
		t.Fatalf("server-audit: %v", err)
	}
	return out
}

func TestServerAuditWhereFromExclusions(t *testing.T) {
	out := genWith(t, map[string]string{"exclude_principals": `NT SERVICE\*`},
		exRule("global", "", "principal", "svc_*", true),
		exRule("instance", "sql-01", "database", "temp'db", true),
		exRule("instance", "sql-01", "application", "SQLAgent?*", true),
		exRule("global", "", "object", "t_100%", true),
		exRule("global", "", "object", "audit.log[*]", true),
		exRule("global", "", "client_host", "10.0.*", true),
		exRule("global", "", "action", "SELECT", true),
		exRule("global", "", "principal", "off*", false),
		exRule("instance", "other", "principal", "other*", true),
		exRule("global", "", "principal", "caf\u00e9*", true),
		exRule("global", "", "principal", "svc_*", true), // duplicate
	)
	want := `WHERE server_principal_name NOT LIKE 'NT SERVICE\%'` +
		` AND server_principal_name NOT LIKE 'svc[_]%'` +
		` AND database_name NOT LIKE 'temp''db'` +
		` AND application_name NOT LIKE 'SQLAgent_%'` +
		` AND (object_name = '' OR object_name NOT LIKE 't[_]100[%]')` +
		` AND (schema_name = '' OR object_name = '' OR schema_name NOT LIKE 'audit' OR object_name NOT LIKE 'log*')`
	if got := strings.Count(out, want); got != 2 {
		t.Fatalf("predicate occurs %d times, want 2 (CREATE and ALTER):\nwant %s\n%s", got, want, out)
	}
	pred := stripComments(out)
	for _, bad := range []string{"10.0", "SELECT'", "off*", "other*", "caf"} {
		if strings.Contains(pred, bad) {
			t.Errorf("%q must stay out of the predicate", bad)
		}
	}
	for _, c := range []string{
		"-- Server-side (applied in the audit WHERE):",
		"-- Agent-side (not applied in the audit WHERE):",
		"client_host", "action", "non-ASCII",
	} {
		if !strings.Contains(out, c) {
			t.Errorf("missing comment %q\n%s", c, out)
		}
	}
}

func TestServerAuditAlterExistingAudit(t *testing.T) {
	out := genWith(t, nil, exRule("global", "", "principal", "svc_*", true))
	pred := `server_principal_name NOT LIKE 'svc[_]%'`
	for _, want := range []string{
		"DECLARE @was_enabled bit = (SELECT is_state_enabled FROM sys.server_audits WHERE name = N'SqlAuditPlatform');",
		"IF @was_enabled = 1\n            ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = OFF);",
		"ALTER SERVER AUDIT [SqlAuditPlatform]\n            WHERE " + pred + ";",
		"BEGIN CATCH", "THROW;",
		"IF @was_enabled = 1 AND EXISTS (SELECT 1 FROM sys.server_audits WHERE name = N'SqlAuditPlatform' AND is_state_enabled = 0)",
		"CREATE SERVER AUDIT [SqlAuditPlatform]",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if strings.Contains(out, "REMOVE WHERE") {
		t.Error("REMOVE WHERE emitted for a non-empty predicate")
	}
	branch := out[strings.Index(out, "ELSE\nBEGIN"):strings.Index(out, "Section 2")]
	off := strings.Index(branch, "WITH (STATE = OFF);")
	alter := strings.Index(branch, "WHERE "+pred+";")
	on := strings.LastIndex(branch, "WITH (STATE = ON);")
	if !(off >= 0 && off < alter && alter < on) {
		t.Errorf("order OFF(%d) < ALTER(%d) < ON(%d) violated", off, alter, on)
	}

	out = genWith(t, nil)
	for _, want := range []string{
		"WHERE name = N'SqlAuditPlatform' AND predicate IS NOT NULL",
		"ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE;",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("empty predicate: missing %q\n%s", want, out)
		}
	}
	if strings.Contains(stripComments(out), "WHERE server_principal_name") {
		t.Error("empty predicate must not create a WHERE")
	}
}

func TestServerAuditPredicateLimit(t *testing.T) {
	var rules []store.ExclusionRule
	for i := 0; i < 200; i++ {
		rules = append(rules, exRule("global", "", "principal", strings.Repeat("x", 100)+string(rune('a'+i%26))+strings.Repeat("y", i), true))
	}
	out := genWith(t, nil, rules...)
	m := whereRe.FindString(stripComments(out))
	if m == "" || len(m) > maxAuditPredicateLen+len("WHERE ") {
		t.Fatalf("predicate length %d exceeds limit %d", len(m), maxAuditPredicateLen)
	}
	if !strings.Contains(out, "exceed") {
		t.Errorf("limit not mentioned in comments")
	}
	// exclude_principals alone over the limit is rejected, not silently dropped.
	big := strings.Repeat("a", 120)
	var parts []string
	for i := 0; i < 40; i++ {
		parts = append(parts, big+string(rune('a'+i%26))+strings.Repeat("b", i))
	}
	_, err := GenerateScriptWithExclusions(scriptInst(), "server-audit", map[string]string{"exclude_principals": strings.Join(parts, ",")}, scriptNow, nil)
	if !isValidation(err) {
		t.Errorf("oversized exclude_principals err = %v", err)
	}
}

func TestGenerateScriptKeepsWhereWhenNoRulesGiven(t *testing.T) {
	out := gen(t, scriptInst(), "server-audit", nil)
	if strings.Contains(out, "REMOVE WHERE") || strings.Contains(out, "@was_enabled") {
		t.Errorf("GenerateScript must not manage the WHERE of an existing audit:\n%s", out)
	}
}

var whereRe = regexp.MustCompile(`(?s)WHERE server_principal_name.*?;`)

func TestAgentPermissionsGrantsViewServerState(t *testing.T) {
	for _, inst := range []store.InstanceRecord{scriptInst(), {ID: "s", Name: "S", SQLAuth: "sql", SQLUsername: "audit_agent"}} {
		out := gen(t, inst, "agent-permissions", nil)
		for _, want := range []string{
			"N'VIEW SERVER STATE', N'CONTROL SERVER'", "p.state IN ('G', 'W')",
			"N'GRANT VIEW SERVER STATE TO ' + QUOTENAME(@login)", "VIEW SERVER SECURITY AUDIT",
		} {
			if !strings.Contains(out, want) {
				t.Errorf("missing %q\n%s", want, out)
			}
		}
	}
}

func TestObjectClauseText(t *testing.T) {
	for pattern, want := range map[string]string{
		"*.*":   `(schema_name = '' OR object_name = '' OR schema_name NOT LIKE '%' OR object_name NOT LIKE '%')`,
		"dbo.*": `(schema_name = '' OR object_name = '' OR schema_name NOT LIKE 'dbo' OR object_name NOT LIKE '%')`,
		"*.x":   `(schema_name = '' OR object_name = '' OR schema_name NOT LIKE '%' OR object_name NOT LIKE 'x')`,
		"*":     `(object_name = '' OR object_name NOT LIKE '%')`,
	} {
		got, _, ok := auditClause(exRule("global", "", "object", pattern, true))
		if !ok || got != want {
			t.Errorf("object %q = %q (ok=%v), want %q", pattern, got, ok, want)
		}
	}
}

// likeRegexp turns an audit LIKE pattern into a case-insensitive regexp.
func likeRegexp(p string) *regexp.Regexp {
	var b strings.Builder
	b.WriteString("(?is)^")
	rs := []rune(p)
	for i := 0; i < len(rs); i++ {
		switch {
		case rs[i] == '%':
			b.WriteString(".*")
		case rs[i] == '_':
			b.WriteString(".")
		case rs[i] == '[' && i+2 < len(rs) && rs[i+2] == ']':
			b.WriteString(regexp.QuoteMeta(string(rs[i+1])))
			i += 2
		default:
			b.WriteString(regexp.QuoteMeta(string(rs[i])))
		}
	}
	b.WriteString("$")
	return regexp.MustCompile(b.String())
}

var (
	termEmpty = regexp.MustCompile(`^(schema_name|object_name) = ''$`)
	termLike  = regexp.MustCompile(`^(schema_name|object_name) NOT LIKE '((?:[^']|'')*)'$`)
)

// serverKeeps evaluates an object clause (an OR of terms) for an event.
func serverKeeps(t *testing.T, clause, schema, object string) bool {
	t.Helper()
	col := map[string]string{"schema_name": schema, "object_name": object}
	inner := strings.TrimSuffix(strings.TrimPrefix(clause, "("), ")")
	for _, term := range strings.Split(inner, " OR ") {
		if m := termEmpty.FindStringSubmatch(term); m != nil {
			if col[m[1]] == "" {
				return true
			}
		} else if m := termLike.FindStringSubmatch(term); m != nil {
			if !likeRegexp(strings.ReplaceAll(m[2], "''", "'")).MatchString(col[m[1]]) {
				return true
			}
		} else {
			t.Fatalf("unparsable term %q in %q", term, clause)
		}
	}
	return false
}

// agentDrops mirrors the agent: the canonical name (no dot when either part is
// empty) or the bare object name matches the glob.
func agentDrops(pattern, schema, object string) bool {
	canonical := schema + "." + object
	switch {
	case schema == "":
		canonical = object
	case object == "":
		canonical = schema
	}
	return store.GlobMatch(pattern, canonical) || store.GlobMatch(pattern, object)
}

func TestObjectClauseNeverBroaderThanAgent(t *testing.T) {
	events := [][2]string{
		{"", ""}, {"", "t_orders"}, {"dbo", ""}, {"dbo", "t_orders"}, {"dbo", "Log"},
		{"audit", "log"}, {"sys", "objects"}, {"a.b", "c"}, {"dbo", "x"}, {"", "x"}, {"x", ""},
	}
	patterns := []string{"*.*", "dbo.*", "*.x", "*", "x", "dbo.t_*", "audit.log", "*.log", "t_?rders", "d*", "*x", "[[]a*", "dbo.[_]x"}
	for _, p := range patterns {
		clause, _, ok := auditClause(exRule("global", "", "object", p, true))
		if !ok {
			continue // agent-side is trivially never broader
		}
		for _, e := range events {
			if !serverKeeps(t, clause, e[0], e[1]) && !agentDrops(p, e[0], e[1]) {
				t.Errorf("pattern %q: server drops schema=%q object=%q but the agent keeps it\n%s", p, e[0], e[1], clause)
			}
		}
	}
	// Object-less events (logins) are never dropped by a wildcard object rule.
	for _, p := range []string{"*.*", "dbo.*", "*.x", "*"} {
		clause, _, _ := auditClause(exRule("global", "", "object", p, true))
		if !serverKeeps(t, clause, "", "") {
			t.Errorf("pattern %q drops events without schema/object", p)
		}
	}
}

func TestPredicateLimitHasMargin(t *testing.T) {
	if maxAuditPredicateLen != 2500 {
		t.Fatalf("maxAuditPredicateLen = %d, want 2500", maxAuditPredicateLen)
	}
	var rules []store.ExclusionRule
	for i := 0; i < 100; i++ {
		rules = append(rules, exRule("global", "", "principal", strings.Repeat("p", 60)+strings.Repeat("q", i), true))
	}
	w, err := buildServerWhere(scriptInst(), "", rules)
	if err != nil {
		t.Fatal(err)
	}
	if n := len(w.predicate); n > 2500 || n < 2300 || len(w.agentSide) == 0 {
		t.Errorf("predicate length %d, agent-side %d: want 2300..2500 with overflow agent-side", n, len(w.agentSide))
	}
}

func TestScriptDocumentsOffOnGap(t *testing.T) {
	out := genWith(t, nil, exRule("global", "", "principal", "svc*", true))
	if !strings.Contains(out, "Every re-run on an existing audit that applies a WHERE toggles the audit OFF and ON") {
		t.Errorf("gap not documented:\n%s", out)
	}
}

func TestCombinedRuleIsNeverPushedToTheAudit(t *testing.T) {
	// Each condition alone could be applied server-side; together they must not.
	rule := store.ExclusionRule{Enabled: true, Scope: store.ExclusionScopeGlobal, Conditions: []store.ExclusionCondition{
		{Field: "principal", Pattern: "svc"}, {Field: "database", Pattern: "sales"},
	}}
	w, err := buildServerWhere(Instance{ID: "i1"}, "", []store.ExclusionRule{rule})
	if err != nil {
		t.Fatal(err)
	}
	if w.predicate != "" || len(w.applied) != 0 {
		t.Fatalf("combined rule applied server-side: %q %v", w.predicate, w.applied)
	}
	want := "principal svc AND database sales (combined rules are filtered by the agent)"
	if len(w.agentSide) != 1 || w.agentSide[0] != want {
		t.Fatalf("comment = %q, want %q", w.agentSide, want)
	}
}
