package factory

import (
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

var scriptNow = time.Date(2025, 3, 4, 5, 6, 7, 0, time.UTC)

func scriptInst() store.InstanceRecord {
	return store.InstanceRecord{
		ID: "sql-01", Name: "SQL 01", Engine: "sqlserver", Host: "db01",
		Categories: "login,dml", AuditPath: `E:\Audits\sql01\*.sqlaudit`, SQLAuth: "windows",
	}
}

func gen(t *testing.T, inst store.InstanceRecord, name string, p map[string]string) string {
	t.Helper()
	out, err := GenerateScript(inst, name, p, scriptNow)
	if err != nil {
		t.Fatalf("%s: %v", name, err)
	}
	return out
}

var (
	blockComment = regexp.MustCompile(`(?s)/\*.*?\*/`)
	lineComment  = regexp.MustCompile(`(?m)--.*$`)
)

func stripComments(s string) string {
	return lineComment.ReplaceAllString(blockComment.ReplaceAllString(s, ""), "")
}

func isValidation(err error) bool {
	var ve *ValidationError
	return errors.As(err, &ve)
}

func TestScriptCatalog(t *testing.T) {
	want := []string{"server-audit", "server-spec", "database-spec", "agent-permissions", "verify", "rollback"}
	got := Scripts()
	if len(got) != len(want) {
		t.Fatalf("got %d scripts", len(got))
	}
	for i, s := range got {
		if s.Name != want[i] || s.Title == "" || s.Description == "" {
			t.Errorf("script %d = %+v", i, s)
		}
		for _, o := range s.Options {
			if o.Key == "" || o.Label == "" || !strings.Contains("string int list bool", o.Type) {
				t.Errorf("%s bad option %+v", s.Name, o)
			}
		}
	}
}

func TestScriptCatalogOptionsSerializeAsEmptyArray(t *testing.T) {
	for _, s := range Scripts() {
		if s.Options == nil {
			t.Errorf("%s has nil options", s.Name)
		}
	}
	raw, err := json.Marshal(Scripts())
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(raw), `"options":null`) {
		t.Fatalf("catalog contains null options: %s", raw)
	}
	var got []struct {
		Name    string          `json:"name"`
		Options json.RawMessage `json:"options"`
	}
	if err := json.Unmarshal(raw, &got); err != nil {
		t.Fatal(err)
	}
	byName := map[string]string{}
	for _, s := range got {
		byName[s.Name] = string(s.Options)
	}
	for _, name := range []string{"verify", "rollback"} {
		if byName[name] != "[]" {
			t.Errorf("%s options = %s, want []", name, byName[name])
		}
	}
}

func TestAllScriptsCommon(t *testing.T) {
	for _, s := range Scripts() {
		out := gen(t, scriptInst(), s.Name, map[string]string{"databases": "AppDb"})
		for _, want := range []string{"sql-01", "SQL 01", "2025-03-04T05:06:07Z", "SET NOCOUNT ON;"} {
			if !strings.Contains(out, want) {
				t.Errorf("%s missing %q", s.Name, want)
			}
		}
		if s.Name != "rollback" && strings.Contains(strings.ToUpper(out), "DROP ") {
			t.Errorf("%s contains DROP", s.Name)
		}
	}
}

func TestServerAuditScript(t *testing.T) {
	out := gen(t, scriptInst(), "server-audit", nil)
	for _, want := range []string{
		"IF NOT EXISTS (SELECT 1 FROM sys.server_audits WHERE name = N'SqlAuditPlatform')",
		"CREATE SERVER AUDIT [SqlAuditPlatform]", `FILEPATH = N'E:\Audits\sql01\'`,
		"MAXSIZE = 256 MB", "MAX_ROLLOVER_FILES = 50", "RESERVE_DISK_SPACE = OFF",
		"QUEUE_DELAY = 1000", "ON_FAILURE = CONTINUE", "ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = ON)",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if strings.Contains(out, "sqlaudit'") || strings.Contains(stripComments(out), "WHERE server_principal_name") {
		t.Error("unexpected pattern or predicate")
	}
	out = gen(t, scriptInst(), "server-audit", map[string]string{
		"audit_dir": `F:\O'Brien`, "max_size_mb": "512", "max_files": "7",
		"exclude_principals": `NT SERVICE\*, svc_?bk,`,
	})
	for _, want := range []string{
		`FILEPATH = N'F:\O''Brien\'`, "MAXSIZE = 512 MB", "MAX_ROLLOVER_FILES = 7",
		`WHERE server_principal_name NOT LIKE 'NT SERVICE\%' AND server_principal_name NOT LIKE 'svc[_]_bk'`,
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	inst := scriptInst()
	inst.AuditPath = ""
	if out := gen(t, inst, "server-audit", nil); !strings.Contains(out, `N'D:\SqlAudit\'`) {
		t.Errorf("default dir missing:\n%s", out)
	}
}

func TestServerSpecScript(t *testing.T) {
	out := gen(t, scriptInst(), "server-spec", nil)
	for _, want := range []string{
		"CREATE SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Server]", "FOR SERVER AUDIT [SqlAuditPlatform]",
		"ADD (SUCCESSFUL_LOGIN_GROUP)", "ADD (FAILED_LOGIN_GROUP)", "ADD (SCHEMA_OBJECT_ACCESS_GROUP)",
		"WITH (STATE = ON)", "IF NOT EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = N'SqlAuditPlatform_Server')",
		"STATE = OFF", "noisiest", "sys.server_audit_specification_details",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if strings.Contains(out, "BACKUP_RESTORE_GROUP") {
		t.Error("unselected group")
	}
	out = gen(t, scriptInst(), "server-spec", map[string]string{"categories": "admin"})
	if !strings.Contains(out, "BACKUP_RESTORE_GROUP") || strings.Contains(out, "FAILED_LOGIN_GROUP") {
		t.Errorf("categories option ignored:\n%s", out)
	}
	if _, err := GenerateScript(scriptInst(), "server-spec", map[string]string{"categories": "bogus"}, scriptNow); !isValidation(err) {
		t.Errorf("bad category err = %v", err)
	}
}

var specAdd = regexp.MustCompile(`(?m)^\s*ADD \(([A-Z0-9_]+)\)`)

// createServerSpecGroups lists the ADD action groups of the first
// CREATE SERVER AUDIT SPECIFICATION block, in order.
func createServerSpecGroups(t *testing.T, out string) []string {
	t.Helper()
	start := strings.Index(out, "CREATE SERVER AUDIT SPECIFICATION")
	if start < 0 {
		t.Fatalf("no CREATE SERVER AUDIT SPECIFICATION:\n%s", out)
	}
	end := strings.Index(out[start:], "WITH (STATE = ON);")
	if end < 0 {
		t.Fatalf("unterminated CREATE SERVER AUDIT SPECIFICATION:\n%s", out)
	}
	var groups []string
	for _, m := range specAdd.FindAllStringSubmatch(out[start:start+end], -1) {
		groups = append(groups, m[1])
	}
	return groups
}

func TestServerSpecServerOperationGroup(t *testing.T) {
	want := []string{"BACKUP_RESTORE_GROUP", "SERVER_STATE_CHANGE_GROUP", "SERVER_OPERATION_GROUP",
		"AUDIT_CHANGE_GROUP", "TRACE_CHANGE_GROUP", "DBCC_GROUP", "SERVER_OBJECT_CHANGE_GROUP", "USER_DEFINED_AUDIT_GROUP"}
	out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "admin"})
	if got := createServerSpecGroups(t, out); !slices.Equal(got, want) {
		t.Fatalf("admin groups = %v, want %v\n%s", got, want, out)
	}
	// The branch that adds missing groups to an existing specification must
	// request each group exactly once too.
	start := strings.Index(out, "INSERT INTO @wanted (group_name) VALUES")
	if start < 0 {
		t.Fatalf("no @wanted block:\n%s", out)
	}
	end := strings.Index(out[start:], "DECLARE @group")
	if end < 0 {
		t.Fatalf("unterminated @wanted block:\n%s", out)
	}
	wanted := out[start : start+end]
	for _, group := range want {
		if n := strings.Count(wanted, "("+nlit(group)+")"); n != 1 {
			t.Errorf("@wanted has %s %d times, want 1", group, n)
		}
	}
	for _, category := range []string{"login", "permission", "ddl", "dml"} {
		out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": category})
		if slices.Contains(createServerSpecGroups(t, out), "SERVER_OPERATION_GROUP") {
			t.Errorf("category %s includes SERVER_OPERATION_GROUP", category)
		}
	}
}

var stage1Groups = map[string][]string{
	"admin":      {"AUDIT_CHANGE_GROUP", "TRACE_CHANGE_GROUP", "DBCC_GROUP", "SERVER_OBJECT_CHANGE_GROUP", "USER_DEFINED_AUDIT_GROUP"},
	"permission": {"SERVER_PRINCIPAL_CHANGE_GROUP", "DATABASE_PRINCIPAL_CHANGE_GROUP", "SERVER_OBJECT_OWNERSHIP_CHANGE_GROUP", "DATABASE_OWNERSHIP_CHANGE_GROUP", "DATABASE_OBJECT_OWNERSHIP_CHANGE_GROUP", "SCHEMA_OBJECT_OWNERSHIP_CHANGE_GROUP", "SERVER_PRINCIPAL_IMPERSONATION_GROUP", "DATABASE_PRINCIPAL_IMPERSONATION_GROUP"},
	"ddl":        {"SENSITIVITY_CLASSIFICATION_CHANGE_GROUP"},
}

func TestServerSpecCoverageGroupsPerCategory(t *testing.T) {
	for category, groups := range stage1Groups {
		out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": category})
		code := stripComments(out)
		for _, grp := range groups {
			if !strings.Contains(code, grp) {
				t.Errorf("category %s: missing %s", category, grp)
			}
		}
		for other, otherGroups := range stage1Groups {
			if other == category {
				continue
			}
			for _, grp := range otherGroups {
				if strings.Contains(out, grp) {
					t.Errorf("category %s contains %s of category %s", category, grp, other)
				}
			}
		}
	}
	// Static groups appear in the create list and the @wanted list of the
	// re-run branch, exactly once each.
	out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "admin,permission"})
	created := createServerSpecGroups(t, out)
	for _, grp := range append(slices.Clone(stage1Groups["admin"]), stage1Groups["permission"]...) {
		if !slices.Contains(created, grp) {
			t.Errorf("CREATE list missing %s", grp)
		}
		if n := strings.Count(out, "("+nlit(grp)+")"); n != 1 {
			t.Errorf("@wanted has %s %d times, want 1", grp, n)
		}
	}
}

func TestServerSpecSensitivityGroupIsVersionGated(t *testing.T) {
	const grp = "SENSITIVITY_CLASSIFICATION_CHANGE_GROUP"
	out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "ddl"})
	if slices.Contains(createServerSpecGroups(t, out), grp) || strings.Contains(out, "("+nlit(grp)+")") {
		t.Fatalf("%s must not be in the static create or @wanted lists:\n%s", grp, out)
	}
	if n := strings.Count(stripComments(out), "ADD ("+grp+")"); n != 1 {
		t.Fatalf("ADD (%s) appears %d times in code, want 1 (dynamic SQL only)", grp, n)
	}
	for _, want := range []string{
		"SERVERPROPERTY(N'ProductVersion')", ">= 15",
		"EXEC (N'ALTER SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Server] ADD (" + grp + ");');",
		"@was_enabled",
		"d.audit_action_name = N'" + grp + "'",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	// The add is only reachable behind the version check.
	i := strings.Index(out, ">= 15")
	j := strings.Index(out, "ADD ("+grp)
	if i < 0 || j < i {
		t.Errorf("group is not after the version check")
	}
	if strings.Contains(gen(t, scriptInst(), "server-spec", map[string]string{"categories": "login,dml,admin,permission"}), grp) {
		t.Errorf("%s emitted without ddl", grp)
	}
}

func TestServerSpecRerunKeepsAuditAndRestoresState(t *testing.T) {
	out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "ddl"})
	code := strings.ToUpper(stripComments(out))
	for _, bad := range []string{"DROP SERVER", "CREATE SERVER AUDIT ["} {
		if strings.Contains(code, bad) {
			t.Errorf("server-spec contains %q", bad)
		}
	}
	for _, want := range []string{
		"IF EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = N'SqlAuditPlatform_Server' AND is_state_enabled = 0)",
		"IF @was_enabled = 1",
		"THROW;",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q", want)
		}
	}
}

func TestServerSpecAuditsXpCmdshellExecution(t *testing.T) {
	out := gen(t, scriptInst(), "server-spec", nil)
	for _, want := range []string{
		"USE [master];",
		"IF DB_ID(N'master') IS NULL OR DB_ID() <> DB_ID(N'master')",
		"THROW 50007",
		"DECLARE @audit_guid uniqueidentifier = (SELECT audit_guid FROM sys.server_audits WHERE name = N'SqlAuditPlatform')",
		"IF @audit_guid IS NULL",
		"THROW 50004",
		"WHERE name = N'SqlAuditPlatform_DB' AND (audit_guid IS NULL OR audit_guid <> @audit_guid)",
		"THROW 50005",
		"FROM sys.database_audit_specifications WHERE audit_guid = @audit_guid",
		"IF @spec_id IS NULL",
		"CREATE DATABASE AUDIT SPECIFICATION [SqlAuditPlatform_DB]",
		"FOR SERVER AUDIT [SqlAuditPlatform]",
		"ADD (EXECUTE ON OBJECT::sys.xp_cmdshell BY public)",
		"ELSE",
		"PRINT N'Reusing database audit specification ' + QUOTENAME(@spec_name)",
		"N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name)",
		"sys.database_audit_specification_details",
		"DECLARE @object_id int = OBJECT_ID(N'sys.xp_cmdshell')",
		"THROW 50008",
		"class_desc = N'OBJECT'",
		"major_id = @object_id",
		"minor_id = 0",
		"audited_principal_id = DATABASE_PRINCIPAL_ID(N'public')",
		"audit_action_name = N'EXECUTE'",
		"WITH (STATE = OFF)",
		"WITH (STATE = ON)",
		"BEGIN CATCH",
		"THROW;",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if n := strings.Count(out, "CREATE DATABASE AUDIT SPECIFICATION"); n != 1 {
		t.Errorf("CREATE DATABASE AUDIT SPECIFICATION appears %d times, want 1", n)
	}
	if n := strings.Count(out, "EXECUTE ON OBJECT::sys.xp_cmdshell BY public"); n != 2 {
		t.Errorf("xp_cmdshell rule appears %d times (create and additive alter), want 2", n)
	}

	// USE, guards and every audit change stay in one batch: a GO would let a
	// client keep going after a failed guard.
	idx := strings.LastIndex(out, "USE [master];")
	if idx < 0 {
		t.Fatal("no USE [master];")
	}
	batch := strings.TrimSpace(out[idx+len("USE [master];"):])
	batch = strings.TrimSpace(strings.TrimSuffix(batch, "GO"))
	if regexp.MustCompile(`(?im)^\s*GO\s*$`).MatchString(batch) {
		t.Errorf("batch separator inside the guarded master block:\n%s", batch)
	}
	rest := batch
	for _, step := range []string{
		"IF DB_ID(N'master') IS NULL OR DB_ID() <> DB_ID(N'master')", "THROW",
		"IF @audit_guid IS NULL", "THROW",
		"WHERE name = N'SqlAuditPlatform_DB'", "THROW",
		"@spec_id = database_specification_id", "@spec_name = name", "WHERE audit_guid = @audit_guid",
		"IF @spec_id IS NULL", "CREATE DATABASE AUDIT SPECIFICATION [SqlAuditPlatform_DB]",
		"ADD (EXECUTE ON OBJECT::sys.xp_cmdshell BY public)",
		"ELSE", "N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name)", "IF NOT EXISTS", "sys.database_audit_specification_details",
		"class_desc = N'OBJECT'", "major_id = @object_id", "minor_id = 0",
		"audited_principal_id = DATABASE_PRINCIPAL_ID(N'public')", "audit_action_name = N'EXECUTE'",
		"WITH (STATE = OFF)", "EXEC (@alter + N' ADD (EXECUTE ON OBJECT::sys.xp_cmdshell BY public);')",
		"BEGIN CATCH", "WITH (STATE = ON)", "THROW;", "END CATCH",
	} {
		_, after, found := strings.Cut(rest, step)
		if !found {
			t.Fatalf("missing or out of order: %q\n%s", step, out)
		}
		rest = after
	}
}

func TestDatabaseSpecScript(t *testing.T) {
	out := gen(t, scriptInst(), "database-spec", map[string]string{"databases": "AppDb, Other", "schema": "sales"})
	for _, want := range []string{
		"USE [AppDb];", "USE [Other];",
		"CREATE DATABASE AUDIT SPECIFICATION [SqlAuditPlatform_DB]", "FOR SERVER AUDIT [SqlAuditPlatform]",
		"ADD (INSERT ON SCHEMA::[sales] BY [public])", "ADD (UPDATE ON SCHEMA::[sales] BY [public])",
		"ADD (DELETE ON SCHEMA::[sales] BY [public])", "WITH (STATE = ON)",
		"IF NOT EXISTS (SELECT 1 FROM sys.database_audit_specifications WHERE name = N'SqlAuditPlatform_DB')",
		"SET NOEXEC ON", "SET NOEXEC OFF",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if strings.Contains(out, "SELECT ON SCHEMA") {
		t.Error("default actions should not include SELECT")
	}
	out = gen(t, scriptInst(), "database-spec", map[string]string{"databases": "x", "actions": "select,execute"})
	if !strings.Contains(out, "ADD (SELECT ON SCHEMA::[dbo] BY [public])") || !strings.Contains(out, "ADD (EXECUTE ON SCHEMA::[dbo]") {
		t.Errorf("actions ignored:\n%s", out)
	}
}

func TestOptionValidation(t *testing.T) {
	bad := []struct {
		script string
		p      map[string]string
	}{
		{"database-spec", nil},
		{"database-spec", map[string]string{"databases": " , "}},
		{"database-spec", map[string]string{"databases": "x]y"}},
		{"database-spec", map[string]string{"databases": "a\nb"}},
		{"database-spec", map[string]string{"databases": "a", "schema": "d]bo"}},
		{"database-spec", map[string]string{"databases": "a", "actions": "TRUNCATE"}},
		{"server-audit", map[string]string{"max_size_mb": "abc"}},
		{"server-audit", map[string]string{"max_size_mb": "1"}},
		{"server-audit", map[string]string{"max_files": "0"}},
		{"server-audit", map[string]string{"audit_dir": "a\nb"}},
		{"server-audit", map[string]string{"exclude_principals": "a\x00b"}},
		{"agent-permissions", map[string]string{"service_account": "a]b"}},
	}
	for _, c := range bad {
		out, err := GenerateScript(scriptInst(), c.script, c.p, scriptNow)
		if !isValidation(err) || out != "" {
			t.Errorf("%s %v: out=%q err=%v", c.script, c.p, out, err)
		}
	}
	if _, err := GenerateScript(scriptInst(), "nope", nil, scriptNow); !errors.Is(err, ErrUnknownScript) {
		t.Errorf("unknown script err = %v", err)
	}
}

func TestAgentPermissionsScriptGrantsInventoryOnSQL2022(t *testing.T) {
	out := gen(t, scriptInst(), "agent-permissions", nil)
	for _, want := range []string{"IF @major >= 16\nBEGIN", "GRANT CONNECT ANY DATABASE TO ' + QUOTENAME(@login)",
		"GRANT VIEW ANY DEFINITION TO ' + QUOTENAME(@login)", "stored procedures", "does not grant reading table data"} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	for _, never := range []string{"SELECT ALL USER SECURABLES", "db_datareader", "GRANT SELECT"} {
		if strings.Contains(out, never) {
			t.Errorf("grants data access: %q", never)
		}
	}
}

func TestDatabaseNameQuotedAndLiteralEscaped(t *testing.T) {
	out := gen(t, scriptInst(), "database-spec", map[string]string{"databases": "O'Neil db"})
	for _, want := range []string{"USE [O'Neil db];", "DB_ID(N'O''Neil db')"} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
}

func TestAgentPermissionsScript(t *testing.T) {
	out := gen(t, scriptInst(), "agent-permissions", nil)
	for _, want := range []string{
		`N'NT AUTHORITY\SYSTEM'`, "CREATE LOGIN", "FROM WINDOWS", "sys.server_principals",
		"SERVERPROPERTY('ProductMajorVersion')", ">= 16", "VIEW SERVER SECURITY AUDIT", "CONTROL SERVER", "QUOTENAME",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	out = gen(t, scriptInst(), "agent-permissions", map[string]string{"service_account": `CORP\svc'x`})
	if !strings.Contains(out, `N'CORP\svc''x'`) {
		t.Errorf("literal not escaped:\n%s", out)
	}

	inst := scriptInst()
	inst.SQLAuth, inst.SQLUsername = "sql", "audit_agent"
	inst.SQLPasswordEnc = []byte("ciphertext-should-never-appear")
	out = gen(t, inst, "agent-permissions", nil)
	for _, want := range []string{"N'audit_agent'", "<<SET_A_STRONG_PASSWORD>>", "CHECK_POLICY = ON", "VIEW SERVER SECURITY AUDIT"} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if strings.Contains(out, "ciphertext") || strings.Contains(out, "FROM WINDOWS") {
		t.Error("sql variant leaked secret or used windows login")
	}
	inst.SQLUsername = ""
	if _, err := GenerateScript(inst, "agent-permissions", nil, scriptNow); !isValidation(err) {
		t.Errorf("empty sql username err = %v", err)
	}
}

func TestVerifyScriptIsReadOnly(t *testing.T) {
	out := gen(t, scriptInst(), "verify", nil)
	for _, want := range []string{
		"sys.server_audits", "is_state_enabled", "sys.server_file_audits", "log_file_path",
		"sys.server_audit_specifications", "sys.server_audit_specification_details", "sys.database_audit_specifications",
		"sys.databases", "sp_executesql", "sys.dm_server_audit_status", "audit_file_path", "audit_file_size", "fn_get_audit_file",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q", want)
		}
	}
	if !strings.Contains(out, "audit_action_name AS group_name") || !strings.Contains(out, "sensitivity_classification_supported") {
		t.Error("verify does not list the configured groups and the version support")
	}
	code := strings.ToUpper(stripComments(out))
	for _, bad := range []string{"CREATE SERVER", "CREATE LOGIN", "GRANT ", "ALTER SERVER", "ALTER DATABASE", "DELETE ", "UPDATE ", "DROP "} {
		if strings.Contains(code, bad) {
			t.Errorf("verify contains %q", bad)
		}
	}
}

func TestRollbackScript(t *testing.T) {
	out := gen(t, scriptInst(), "rollback", nil)
	code := stripComments(out)
	for _, want := range []string{
		"ALTER SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Server]", "ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = OFF)",
		"ALTER DATABASE AUDIT SPECIFICATION", "STATE = OFF",
	} {
		if !strings.Contains(code, want) {
			t.Errorf("active code missing %q\n%s", want, out)
		}
	}
	if strings.Contains(strings.ToUpper(code), "DROP ") {
		t.Errorf("DROP outside comment:\n%s", code)
	}
	for _, want := range []string{"/*", "DROP SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Server]", "DROP SERVER AUDIT [SqlAuditPlatform]", "DROP DATABASE AUDIT SPECIFICATION", "WARNING", "uncomment"} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q", want)
		}
	}
}

func TestHeaderSanitizesInstanceName(t *testing.T) {
	inst := scriptInst()
	inst.Name = "x\nDROP LOGIN sa;--"
	out := gen(t, inst, "server-spec", nil)
	if strings.Contains(stripComments(out), "DROP LOGIN") {
		t.Errorf("name escaped the header comment:\n%s", out)
	}
}

func TestTableAuditScript(t *testing.T) {
	targets := []TableAuditTarget{
		{SchemaName: "sales", TableName: "Pedidos", Actions: []string{"delete", "INSERT", "select"}},
		{SchemaName: "dbo", TableName: "Clientes", Actions: []string{"UPDATE", "SELECT", "select"}},
	}
	out, err := GenerateTableAuditScript(scriptInst(), "AppDb", targets, scriptNow)
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{
		"sql-01", "SQL 01", "2025-03-04T05:06:07Z", "SET NOCOUNT ON;",
		"USE [AppDb];",
		"SELECT audit_guid FROM sys.server_audits WHERE name = N'SqlAuditPlatform'",
		"FROM sys.database_audit_specifications WHERE audit_guid = @audit_guid",
		"IF @spec_id IS NULL",
		"CREATE DATABASE AUDIT SPECIFICATION [sqlaudit_tables]",
		"FOR SERVER AUDIT [SqlAuditPlatform]",
		"ADD (SELECT, UPDATE ON [dbo].[Clientes] BY public)",
		"ADD (DELETE, INSERT, SELECT ON [sales].[Pedidos] BY public)",
		"N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name)",
		"WITH (STATE = ON)",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if strings.Index(out, "[dbo].[Clientes]") > strings.Index(out, "[sales].[Pedidos]") {
		t.Errorf("tables are not sorted deterministically:\n%s", out)
	}
	reversed := []TableAuditTarget{targets[1], targets[0]}
	same, err := GenerateTableAuditScript(scriptInst(), "AppDb", reversed, scriptNow)
	if err != nil {
		t.Fatal(err)
	}
	if same != out {
		t.Errorf("script depends on input order:\n%s\n---\n%s", out, same)
	}
	quoted, err := GenerateTableAuditScript(scriptInst(), "AppDb", []TableAuditTarget{
		{SchemaName: "dbo", TableName: "O'Brien", Actions: []string{"SELECT"}},
	}, scriptNow)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(quoted, "N'O''Brien'") || !strings.Contains(quoted, "[dbo].[O'Brien]") {
		t.Errorf("identifier literal not escaped:\n%s", quoted)
	}

	bad := []struct {
		name, db string
		tables   []TableAuditTarget
	}{
		{"no tables", "AppDb", nil},
		{"empty database", "", targets},
		{"bad database", "x]y", targets},
		{"bad schema", "AppDb", []TableAuditTarget{{SchemaName: "d]bo", TableName: "t", Actions: []string{"SELECT"}}}},
		{"bad table", "AppDb", []TableAuditTarget{{SchemaName: "dbo", TableName: "a\nb", Actions: []string{"SELECT"}}}},
		{"bad action", "AppDb", []TableAuditTarget{{SchemaName: "dbo", TableName: "t", Actions: []string{"TRUNCATE"}}}},
		{"no actions", "AppDb", []TableAuditTarget{{SchemaName: "dbo", TableName: "t"}}},
	}
	for _, c := range bad {
		t.Run(c.name, func(t *testing.T) {
			out, err := GenerateTableAuditScript(scriptInst(), c.db, c.tables, scriptNow)
			if !isValidation(err) || out != "" {
				t.Errorf("out=%q err=%v, want validation error", out, err)
			}
		})
	}
}

func TestTableAuditScriptProtectsTargetAndReusesBoundSpec(t *testing.T) {
	out, err := GenerateTableAuditScript(scriptInst(), "O'Neil db", []TableAuditTarget{
		{SchemaName: "sales ops", TableName: "O'Brien", Actions: []string{"SELECT"}},
	}, scriptNow)
	if err != nil {
		t.Fatal(err)
	}
	// GO ends the batch even if USE failed. All guards must protect all DDL.
	_, batch, ok := strings.Cut(stripComments(out), "USE [O'Neil db];")
	if !ok {
		t.Fatal("missing quoted database selection")
	}
	batch = strings.TrimSuffix(strings.TrimSpace(batch), "GO")
	if regexp.MustCompile(`(?im)^\s*GO\s*$`).MatchString(batch) {
		t.Error("batch separator between database selection, guards and audit DDL")
	}
	// Check execution order, not just the presence of a guard somewhere.
	rest := batch
	for _, step := range []string{
		"IF DB_ID(N'O''Neil db') IS NULL OR DB_ID() <> DB_ID(N'O''Neil db')",
		"THROW", "IF @audit_guid IS NULL", "THROW",
		"name = N'sqlaudit_tables' AND (audit_guid IS NULL OR audit_guid <> @audit_guid)", "THROW",
		"@spec_id = database_specification_id", "@spec_name = name", "WHERE audit_guid = @audit_guid",
		"OBJECT_ID(QUOTENAME(schema_name) + N'.' + QUOTENAME(table_name), N'U')",
		"WHERE object_id IS NULL", "THROW",
		"IF @spec_id IS NULL", "CREATE DATABASE AUDIT SPECIFICATION [sqlaudit_tables]",
		"ADD (SELECT ON [sales ops].[O'Brien] BY public)", "ELSE",
		"N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name)",
		"WHERE NOT EXISTS", "sys.database_audit_specification_details", "d.database_specification_id = @spec_id",
		"d.class_desc = N'TABLE'", "d.major_id = w.object_id", "d.minor_id = 0",
		"d.audited_principal_id = DATABASE_PRINCIPAL_ID(N'public')", "d.audit_action_name = w.action_name",
		"IF LEN(@changes) > 0", "IF @was_enabled = 1", "WITH (STATE = OFF)", "EXEC (@alter + @changes",
		"BEGIN CATCH", "WITH (STATE = ON)", "THROW;", "END CATCH",
		"IF LEN(@changes) > 0 OR @was_enabled = 0", "WITH (STATE = ON)",
	} {
		_, after, found := strings.Cut(rest, step)
		if !found {
			t.Fatalf("missing or out of order: %q\n%s", step, out)
		}
		rest = after
	}
	for _, want := range []string{
		"Additive only", "N'sales ops', N'O''Brien', N'SELECT'",
		"QUOTENAME(w.schema_name) + N'.' + QUOTENAME(w.table_name) + N' BY public)'",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q", want)
		}
	}
	for _, unsafe := range []string{"DROP ", "ALTER DATABASE AUDIT SPECIFICATION [sqlaudit_tables]", "class_desc = N'OBJECT'"} {
		if strings.Contains(batch, unsafe) {
			t.Errorf("unsafe audit update: %q", unsafe)
		}
	}
}

func TestTableAuditScriptBatchesMoreThanThousandActions(t *testing.T) {
	targets := make([]TableAuditTarget, 251)
	for i := range targets {
		targets[i] = TableAuditTarget{
			SchemaName: "dbo", TableName: fmt.Sprintf("T%03d", i),
			Actions: []string{"SELECT", "INSERT", "UPDATE", "DELETE"},
		}
	}
	out, err := GenerateTableAuditScript(scriptInst(), "AppDb", targets, scriptNow)
	if err != nil {
		t.Fatal(err)
	}
	total := 0
	for _, insert := range strings.Split(out, "INSERT INTO @wanted")[1:] {
		values, _, terminated := strings.Cut(insert, ";")
		n := strings.Count(values, "(N'dbo', N'T")
		if !terminated || n == 0 || n > 1000 {
			t.Fatalf("INSERT VALUES has %d rows (terminated: %v), want 1..1000", n, terminated)
		}
		total += n
	}
	if total != 1004 || strings.Count(out, "ADD (DELETE, INSERT, SELECT, UPDATE ON [dbo].[T") != len(targets) {
		t.Fatalf("expected 251 CREATE targets and 1004 requested actions, got %d actions", total)
	}
}

func TestSetupSQLAuditEqualsServerAuditPlusSpec(t *testing.T) {
	inst := scriptInst()
	want := gen(t, inst, "server-audit", nil) + "\n" + gen(t, inst, "server-spec", nil)
	if got := setupSQLAuditScript(inst, scriptNow); got != want {
		t.Errorf("bundle script differs from generator output:\n%s", got)
	}
	inst.AuditPath = ""
	if got := setupSQLAuditScript(inst, scriptNow); !strings.Contains(got, "N'$(AUDIT_DIR)'") {
		t.Errorf("bundle without audit path must keep the sqlcmd variable:\n%s", got)
	}
}

func TestServerSpecAuditsPasswordChanges(t *testing.T) {
	const group = "LOGIN_CHANGE_PASSWORD_GROUP"
	out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "permission"})
	if !slices.Contains(createServerSpecGroups(t, out), group) {
		t.Errorf("CREATE list misses %s", group)
	}
	if n := strings.Count(out, "("+nlit(group)+")"); n != 1 {
		t.Errorf("@wanted has %s %d times, want 1", group, n)
	}
	if !slices.Contains(ExpectedServerGroups("permission", 0).Required, group) {
		t.Errorf("expected groups miss %s", group)
	}
	if other := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "login,ddl,dml,admin"}); strings.Contains(other, group) {
		t.Errorf("%s emitted without permission", group)
	}
}

func TestServerSpecAddGroupsLeavesSpecificationOn(t *testing.T) {
	out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "permission"})
	// A failed OFF or ADD switches the specification on again and rethrows.
	rest := out
	for _, step := range []string{
		"BEGIN TRY", "ALTER SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Server] WITH (STATE = OFF);",
		"EXEC (@sql);", "END TRY", "BEGIN CATCH",
		"IF EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = N'SqlAuditPlatform_Server' AND is_state_enabled = 0)",
		"ALTER SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Server] WITH (STATE = ON);",
		"THROW;", "END CATCH",
		"ALTER SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Server] WITH (STATE = ON);",
	} {
		_, after, found := strings.Cut(rest, step)
		if !found {
			t.Fatalf("missing or out of order: %q\n%s", step, out)
		}
		rest = after
	}
}
