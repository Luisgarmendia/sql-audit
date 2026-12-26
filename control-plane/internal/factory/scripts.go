package factory

import (
	"errors"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"
)

// Object names shared by every generated script.
const (
	// linuxAuditDir is the default folder for SQL Server on Linux (owned by the mssql user).
	linuxAuditDir = `/var/opt/mssql/audit`

	auditName      = "SqlAuditPlatform"
	serverSpecName = "SqlAuditPlatform_Server"
	dbSpecName     = "SqlAuditPlatform_DB"

	defaultAuditDir   = `D:\SqlAudit`
	defaultMaxSizeMB  = 256
	defaultMaxFiles   = 50
	maxScriptInt      = 2147483647
	minAuditSizeMB    = 2
	maxIdentifierLen  = 128
	maxScriptTextLen  = 4000
	passwordMarker    = "<<SET_A_STRONG_PASSWORD>>"
	defaultSvcAccount = `NT AUTHORITY\SYSTEM`
)

// ManualCommand is what an operator runs on the agent's server.
type ManualCommand struct {
	OS      string `json:"os"`
	Command string `json:"command"`
}

// RestartCommands returns the command that restarts the agent of instanceID by
// hand (elevated PowerShell on Windows, a shell on Linux): the one for os, or
// both when os is unknown.
func RestartCommands(instanceID, os string) []ManualCommand {
	suffix, err := ServiceSuffix(instanceID)
	if err != nil {
		return []ManualCommand{}
	}
	all := []ManualCommand{
		{OSWindows, "Restart-Service -Name '" + windowsServicePrefix + suffix + "'"},
		{OSLinux, "sudo systemctl restart " + linuxServicePrefix + suffix},
	}
	for _, c := range all {
		if c.OS == os {
			return []ManualCommand{c}
		}
	}
	return all
}

// ErrUnknownScript is returned by GenerateScript for a script name that does
// not exist. Invalid option values return a *ValidationError instead.
var ErrUnknownScript = errors.New("unknown script")

// ScriptOption describes one option a script accepts. Type is one of
// string, int, list or bool; Default is the text used when the option is empty.
type ScriptOption struct {
	Key     string `json:"key"`
	Label   string `json:"label"`
	Type    string `json:"type"`
	Default string `json:"default"`
}

// ScriptInfo describes one generable script.
type ScriptInfo struct {
	Name        string         `json:"name"`
	Title       string         `json:"title"`
	Description string         `json:"description"`
	Options     []ScriptOption `json:"options"`
}

type scriptDef struct {
	info ScriptInfo
	gen  func(g *scriptGen) error
}

var scriptDefs = []scriptDef{
	{ScriptInfo{
		Name: "server-audit", Title: "Create the server audit",
		Description: "Creates the SQL Server audit that writes to files the agent reads. Safe to re-run: an existing audit, including its WHERE filter, is never changed silently.",
		Options: []ScriptOption{
			{"audit_dir", "Audit folder (derived from the instance audit path when empty)", "string", ""},
			{"max_size_mb", "Maximum size of each audit file (MB)", "int", strconv.Itoa(defaultMaxSizeMB)},
			{"max_files", "Maximum rollover files", "int", strconv.Itoa(defaultMaxFiles)},
		}}, genServerAudit},
	{ScriptInfo{
		Name: "server-spec", Title: "Create the server audit specification",
		Description: "Adds the audit action groups of the selected categories to the server audit. Missing groups are added to an existing specification.",
		Options: []ScriptOption{
			{"categories", "Categories (login, permission, ddl, dml, admin)", "list", ""},
		}}, genServerSpec},
	{ScriptInfo{
		Name: "database-spec", Title: "Create database audit specifications",
		Description: "Audits data access on a schema of each listed database (INSERT, UPDATE, DELETE by default).",
		Options: []ScriptOption{
			{"databases", "Databases (required)", "list", ""},
			{"actions", "Actions (SELECT, INSERT, UPDATE, DELETE, EXECUTE)", "list", "INSERT,UPDATE,DELETE"},
			{"schema", "Schema to audit", "string", "dbo"},
		}}, genDatabaseSpec},
	{ScriptInfo{
		Name: "agent-permissions", Title: "Grant the agent its permissions",
		Description: "Creates the login the agent connects with (when missing) and grants it the permission to read audit files.",
		Options: []ScriptOption{
			{"service_account", "Windows account (windows authentication only)", "string", defaultSvcAccount},
		}}, genAgentPermissions},
	{ScriptInfo{
		Name: "verify", Title: "Verify the audit configuration",
		Description: "Read-only report of the audit, its specifications, runtime status and newest recorded event.",
		Options:     []ScriptOption{},
	}, genVerify},
	{ScriptInfo{
		Name: "rollback", Title: "Roll back the audit configuration",
		Description: "Switches the audit and its specifications off. Removing them is possible only after uncommenting a clearly marked block.",
		Options:     []ScriptOption{},
	}, genRollback},
}

// Scripts lists the available scripts and their options.
func Scripts() []ScriptInfo {
	out := make([]ScriptInfo, len(scriptDefs))
	for i, d := range scriptDefs {
		out[i] = d.info
	}
	return out
}

// GenerateScript renders script name for inst. params holds the raw option
// values by key (empty = default). now is stamped, in UTC, in the header.
func GenerateScript(inst Instance, name string, params map[string]string, now time.Time) (string, error) {
	for _, d := range scriptDefs {
		if d.info.Name != name {
			continue
		}
		g := &scriptGen{inst: inst, params: params, info: d.info, now: now.UTC()}
		g.header()
		if err := d.gen(g); err != nil {
			return "", &ValidationError{Err: err}
		}
		return g.b.String(), nil
	}
	return "", fmt.Errorf("%w %q", ErrUnknownScript, name)
}

type scriptGen struct {
	inst   Instance
	params map[string]string
	info   ScriptInfo
	now    time.Time
	// auditDirLiteral, when set, is emitted as-is (already escaped) instead
	// of the derived folder; the agent bundle uses it for a sqlcmd variable.
	auditDirLiteral string
	b               strings.Builder
}

func (g *scriptGen) opt(key string) string { return strings.TrimSpace(g.params[key]) }

func (g *scriptGen) w(s string) { g.b.WriteString(s) }

func (g *scriptGen) header() {
	g.w("-- ============================================================================\n")
	g.w("-- SQL Audit platform script: " + g.info.Title + "\n")
	g.w("-- Instance : " + commentText(g.inst.ID) + " (" + commentText(g.inst.Name) + ")\n")
	g.w("-- Generated: " + g.now.Format(time.RFC3339) + " (UTC)\n")
	g.w("-- Purpose  : " + g.info.Description + "\n")
	g.w("-- Target   : SQL Server 2016 or later. Idempotent: safe to run more than once.\n")
	g.w("-- ============================================================================\n")
	g.w("SET NOCOUNT ON;\nGO\n\n")
}

func (g *scriptGen) section(title string) { g.w("-- ----- " + title + " -----\n") }

// commentText flattens s onto one line so it cannot escape a "--" comment.
func commentText(s string) string {
	return strings.Map(func(r rune) rune {
		if r < ' ' || r == 0x7f || r == 0x2028 || r == 0x2029 {
			return ' '
		}
		return r
	}, s)
}

func lit(s string) string      { return strings.ReplaceAll(s, "'", "''") }
func nlit(s string) string     { return "N'" + lit(s) + "'" }
func bracket(s string) string  { return "[" + strings.ReplaceAll(s, "]", "]]") + "]" }
func hasControl(s string) bool { return strings.IndexFunc(s, isControl) >= 0 }

func isControl(r rune) bool { return r < ' ' || r == 0x7f }

func checkIdentifier(label, v string) error {
	switch {
	case v == "":
		return fmt.Errorf("%s must not be empty", label)
	case len(v) > maxIdentifierLen:
		return fmt.Errorf("%s is longer than %d bytes", label, maxIdentifierLen)
	case hasControl(v):
		return fmt.Errorf("%s contains control characters", label)
	case strings.Contains(v, "]"):
		return fmt.Errorf("%s must not contain ]", label)
	}
	return nil
}

func splitList(s string) []string {
	var out []string
	seen := map[string]bool{}
	for _, p := range strings.Split(s, ",") {
		p = strings.TrimSpace(p)
		if p != "" && !seen[p] {
			seen[p] = true
			out = append(out, p)
		}
	}
	return out
}

func (g *scriptGen) intOpt(key string, def, min int) (int, error) {
	v := g.opt(key)
	if v == "" {
		return def, nil
	}
	n, err := strconv.ParseInt(v, 10, 32)
	if err != nil || n < int64(min) || n > maxScriptInt {
		return 0, fmt.Errorf("%s must be an integer between %d and %d", key, min, maxScriptInt)
	}
	return int(n), nil
}

// withSeparator ends dir with its own path separator (backslash by default).
func withSeparator(dir string) (string, string) {
	sep := `\`
	if strings.Contains(dir, "/") && !strings.Contains(dir, `\`) {
		sep = "/"
	}
	if !strings.HasSuffix(dir, sep) {
		dir += sep
	}
	return dir, sep
}

// auditDir resolves the audit folder: the audit_dir option, else the folder
// of the instance audit_path pattern, else the documented default.
func (g *scriptGen) auditDir() (dir, sep string, err error) {
	if v := g.opt("audit_dir"); v != "" {
		if hasControl(v) || len(v) > maxScriptTextLen {
			return "", "", errors.New("audit_dir contains control characters or is too long")
		}
		dir, sep = withSeparator(v)
		return dir, sep, nil
	}
	if p := g.inst.AuditPath; p != "" {
		if i := strings.LastIndexAny(p, `\/`); i >= 0 {
			dir, sep = withSeparator(p[:i+1])
			return dir, sep, nil
		}
	}
	dir, sep = withSeparator(defaultAuditDir)
	return dir, sep, nil
}

func genServerAudit(g *scriptGen) error {
	size, err := g.intOpt("max_size_mb", defaultMaxSizeMB, minAuditSizeMB)
	if err != nil {
		return err
	}
	files, err := g.intOpt("max_files", defaultMaxFiles, 1)
	if err != nil {
		return err
	}
	// Without a configured folder the host OS is unknown at script time, so the
	// script picks the default folder while it runs on the server.
	runtimeDir := g.auditDirLiteral == "" && g.opt("audit_dir") == "" && g.inst.AuditPath == ""
	dirSQL, pathDiffers := "", ""
	switch {
	case runtimeDir:
		dirSQL = "<" + defaultAuditDir + `\ on Windows, ` + linuxAuditDir + "/ on Linux>"
		pathDiffers = " OR (CASE WHEN RIGHT(log_file_path, 1) = RIGHT(@audit_dir, 1) THEN log_file_path ELSE log_file_path + RIGHT(@audit_dir, 1) END) <> @audit_dir"
	case g.auditDirLiteral != "":
		dirSQL = g.auditDirLiteral
	default:
		dir, sep, err := g.auditDir()
		if err != nil {
			return err
		}
		dirSQL = lit(dir)
		pathDiffers = fmt.Sprintf(" OR (CASE WHEN RIGHT(log_file_path, 1) = N'%s' THEN log_file_path ELSE log_file_path + N'%s' END) <> N'%s'", sep, sep, dirSQL)
	}
	to := fmt.Sprintf("TO FILE (FILEPATH = N'%s', MAXSIZE = %d MB, MAX_ROLLOVER_FILES = %d, RESERVE_DISK_SPACE = OFF)", dirSQL, size, files)

	g.w("-- The audit folder must exist and be writable by the SQL Server service account.\n")
	g.w("-- The agent reads <folder>*.sqlaudit (AUDIT_PATH in agent.conf).\n")
	g.writeWhereGuidance()
	g.w("USE [master];\nGO\n\n")
	g.section("Section 1: create the server audit when missing")
	if runtimeDir {
		g.w("-- No audit_path or audit_dir: SQL Server on Linux uses " + linuxAuditDir + "/ (the folder must exist and be owned by the mssql user), Windows uses " + defaultAuditDir + `\` + ".\n")
		g.w("DECLARE @audit_dir nvarchar(260) = CASE WHEN @@VERSION LIKE N'%on Linux%' THEN N'" + linuxAuditDir + "/' ELSE N'" + lit(defaultAuditDir) + `\' END;` + "\n")
	}
	g.w("IF NOT EXISTS (SELECT 1 FROM sys.server_audits WHERE name = " + nlit(auditName) + ")\nBEGIN\n")
	if runtimeDir {
		create := "CREATE SERVER AUDIT " + bracket(auditName) + "\n    TO FILE (FILEPATH = N'"
		tail := fmt.Sprintf("', MAXSIZE = %d MB, MAX_ROLLOVER_FILES = %d, RESERVE_DISK_SPACE = OFF)\n    WITH (QUEUE_DELAY = 1000, ON_FAILURE = CONTINUE)", size, files)
		g.w("    EXEC (N'" + lit(create) + "' + @audit_dir + N'" + lit(tail) + "');")
	} else {
		g.w("    CREATE SERVER AUDIT " + bracket(auditName) + "\n    " + to + "\n    WITH (QUEUE_DELAY = 1000, ON_FAILURE = CONTINUE);")
	}
	g.w("\n    PRINT N'Created server audit " + bracket(auditName) + ".';\nEND\nELSE\nBEGIN\n")
	g.w("    DECLARE @current_predicate nvarchar(3000) = (SELECT predicate FROM sys.server_audits WHERE name = " + nlit(auditName) + ");\n")
	g.w("    IF @current_predicate IS NOT NULL\n    BEGIN\n")
	g.w("        PRINT N'Current audit WHERE predicate (left untouched by this script):';\n")
	g.w("        PRINT @current_predicate;\n")
	g.w("        PRINT N'If an earlier version wrote exclusion clauses there, restore your own filter or remove it (see the guidance at the top of this script).';\n")
	g.w("    END\n")
	g.w("    IF EXISTS (SELECT 1 FROM sys.server_file_audits WHERE name = " + nlit(auditName) +
		" AND (max_file_size <> " + strconv.Itoa(size) + " OR max_rollover_files <> " + strconv.Itoa(files) + pathDiffers + "))\n")
	g.w("        PRINT N'Server audit " + bracket(auditName) + " exists with different settings; it was NOT changed. See the guidance in this script.';\n")
	g.w("    ELSE\n        PRINT N'Server audit " + bracket(auditName) + " already exists as configured.';\nEND\nGO\n\n")
	g.w("-- Guidance when the existing audit differs (run manually, after review):\n")
	g.w("--   ALTER SERVER AUDIT " + bracket(auditName) + " WITH (STATE = OFF);\n")
	g.w("--   ALTER SERVER AUDIT " + bracket(auditName) + " " + to + ";\n")
	g.w("--   ALTER SERVER AUDIT " + bracket(auditName) + " WITH (STATE = ON);\n\n")
	g.section("Section 2: enable the server audit")
	g.w("ALTER SERVER AUDIT " + bracket(auditName) + " WITH (STATE = ON);\nGO\n")
	return nil
}

// groupsForCategories maps a category CSV to audit groups; empty selects all.
func groupsForCategories(categories string) []string {
	selected := map[string]bool{}
	for _, c := range strings.Split(categories, ",") {
		selected[strings.ToLower(strings.TrimSpace(c))] = true
	}
	all := len(selected) == 1 && selected[""]
	var groups []string
	for _, cg := range categoryGroups {
		if all || selected[cg.category] {
			groups = append(groups, cg.groups...)
		}
	}
	return groups
}

func genServerSpec(g *scriptGen) error {
	cats := g.opt("categories")
	if cats != "" {
		var err error
		if cats, err = normalizeCategories(cats); err != nil {
			return err
		}
	} else {
		cats = g.inst.Categories
	}
	groups := groupsForCategories(cats)
	spec, audit := bracket(serverSpecName), bracket(auditName)
	wantSensitivity := slices.Contains(groups, sensitivityGroup)
	g.w("-- Groups: " + strings.Join(groups, ", ") + "\n")
	if wantSensitivity {
		g.w("-- " + sensitivityGroup + " needs SQL Server 2019+; it is added in Section 1b only when the\n")
		g.w("-- server reports major version 15 or later, so this script runs on every version.\n")
	}
	groups = slices.DeleteFunc(slices.Clone(groups), func(s string) bool { return s == sensitivityGroup })
	if slices.Contains(groups, "SCHEMA_OBJECT_ACCESS_GROUP") {
		g.w("-- Note: SCHEMA_OBJECT_ACCESS_GROUP (category dml) records every access to every\n")
		g.w("-- object and is by far the noisiest group; enable it only when you need it.\n")
	}
	g.w("-- Section 2 also audits EXECUTE on sys.xp_cmdshell in master: the server groups\n")
	g.w("-- record enabling or disabling it, not each execution.\n")
	g.w("USE [master];\nGO\n\n")
	g.w("IF NOT EXISTS (SELECT 1 FROM sys.server_audits WHERE name = " + nlit(auditName) + ")\n")
	g.w("    THROW 50001, N'Server audit " + bracket(auditName) + " does not exist. Run the server-audit script first.', 1;\nGO\n\n")
	g.section("Section 1: create the specification, or add the missing groups")
	g.w("IF NOT EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = " + nlit(serverSpecName) + ")\nBEGIN\n")
	g.w("    CREATE SERVER AUDIT SPECIFICATION " + spec + "\n    FOR SERVER AUDIT " + audit + "\n")
	for i, grp := range groups {
		sep := ","
		if i == len(groups)-1 {
			sep = ""
		}
		g.w("        ADD (" + grp + ")" + sep + "\n")
	}
	g.w("    WITH (STATE = ON);\n    PRINT N'Created server audit specification " + spec + ".';\nEND\nELSE\nBEGIN\n")
	g.w("    DECLARE @wanted TABLE (group_name sysname NOT NULL);\n    INSERT INTO @wanted (group_name) VALUES\n")
	for i, grp := range groups {
		sep := ","
		if i == len(groups)-1 {
			sep = ";"
		}
		g.w("        (" + nlit(grp) + ")" + sep + "\n")
	}
	g.w("    DECLARE @group sysname, @sql nvarchar(max);\n")
	g.w("    DECLARE missing_groups CURSOR LOCAL STATIC READ_ONLY FOR\n")
	g.w("        SELECT w.group_name FROM @wanted AS w\n        WHERE NOT EXISTS (SELECT 1\n")
	g.w("            FROM sys.server_audit_specifications AS s\n")
	g.w("            JOIN sys.server_audit_specification_details AS d ON d.server_specification_id = s.server_specification_id\n")
	g.w("            WHERE s.name = " + nlit(serverSpecName) + " AND d.audit_action_name = w.group_name);\n")
	g.w("    OPEN missing_groups;\n    FETCH NEXT FROM missing_groups INTO @group;\n")
	g.w("    IF @@FETCH_STATUS = 0\n    BEGIN\n")
	// A failed change switches the specification on again. A cancelled batch or
	// a killed session never reaches CATCH.
	g.w("        BEGIN TRY\n")
	g.w("        ALTER SERVER AUDIT SPECIFICATION " + spec + " WITH (STATE = OFF);\n")
	g.w("        WHILE @@FETCH_STATUS = 0\n        BEGIN\n")
	g.w("            SET @sql = N'ALTER SERVER AUDIT SPECIFICATION " + spec + " ADD (' + @group + N');';\n")
	g.w("            EXEC (@sql);\n            FETCH NEXT FROM missing_groups INTO @group;\n        END\n")
	g.w("        END TRY\n        BEGIN CATCH\n")
	g.w("            IF EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = " + nlit(serverSpecName) + " AND is_state_enabled = 0)\n")
	g.w("                ALTER SERVER AUDIT SPECIFICATION " + spec + " WITH (STATE = ON);\n")
	g.w("            THROW;\n        END CATCH;\n")
	g.w("        ALTER SERVER AUDIT SPECIFICATION " + spec + " WITH (STATE = ON);\n")
	g.w("        PRINT N'Added the missing groups to " + spec + ".';\n    END\n")
	g.w("    ELSE\n    BEGIN\n        PRINT N'" + spec + " already has every requested group.';\n")
	g.w("        IF EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = " + nlit(serverSpecName) + " AND is_state_enabled = 0)\n")
	g.w("            ALTER SERVER AUDIT SPECIFICATION " + spec + " WITH (STATE = ON);\n    END\n")
	g.w("    CLOSE missing_groups;\n    DEALLOCATE missing_groups;\nEND\nGO\n")
	if wantSensitivity {
		g.sensitivityStep(spec)
	}

	// xp_cmdshell execution is an OBJECT-level action, so no server audit group
	// covers it. Audit it in master with the same reusable, additive pattern as
	// the followed-tables script: reuse the specification already bound to the
	// audit and only add the rule when it is missing.
	g.w("\n-- ----- Section 2: audit xp_cmdshell execution in master -----\n")
	g.w("-- SERVER_OPERATION_GROUP records enabling or disabling xp_cmdshell, not its use.\n")
	g.w("-- This database audit specification records every EXECUTE on sys.xp_cmdshell.\n")
	g.w("-- Additive only: it reuses the specification bound to this audit when present.\n")
	g.w("-- A specification with this name still bound to a previous audit is dropped and recreated.\n")
	g.w("USE [master];\n")
	g.w("IF DB_ID(N'master') IS NULL OR DB_ID() <> DB_ID(N'master')\n")
	g.w("    THROW 50007, N'Cannot use master. No audit changes made.', 1;\n\n")
	g.w("DECLARE @audit_guid uniqueidentifier = (SELECT audit_guid FROM sys.server_audits WHERE name = " + nlit(auditName) + ");\n")
	g.w("IF @audit_guid IS NULL\n    THROW 50004, N'Server audit is missing or not visible. Check the server-audit script and permissions.', 1;\n")
	g.w("IF EXISTS (SELECT 1 FROM sys.database_audit_specifications\n")
	g.w("           WHERE name = " + nlit(dbSpecName) + " AND (audit_guid IS NULL OR audit_guid <> @audit_guid))\n")
	g.w("BEGIN\n")
	g.w("    IF EXISTS (SELECT 1 FROM sys.database_audit_specifications\n")
	g.w("               WHERE name = " + nlit(dbSpecName) + " AND is_state_enabled = 1)\n")
	g.w("        ALTER DATABASE AUDIT SPECIFICATION " + bracket(dbSpecName) + " WITH (STATE = OFF);\n")
	g.w("    DROP DATABASE AUDIT SPECIFICATION " + bracket(dbSpecName) + ";\n")
	g.w("    PRINT N'Dropped database audit specification " + lit(bracket(dbSpecName)) + " bound to a previous server audit.';\n")
	g.w("END\n")
	g.w("DECLARE @spec_id int, @spec_name sysname, @was_enabled bit;\n")
	g.w("SELECT @spec_id = database_specification_id, @spec_name = name, @was_enabled = is_state_enabled\n")
	g.w("FROM sys.database_audit_specifications WHERE audit_guid = @audit_guid;\n\n")
	g.w("IF @spec_id IS NULL\nBEGIN\n")
	g.w("    CREATE DATABASE AUDIT SPECIFICATION " + bracket(dbSpecName) + "\n")
	g.w("    FOR SERVER AUDIT " + audit + "\n")
	g.w("        ADD (EXECUTE ON OBJECT::sys.xp_cmdshell BY public)\n")
	g.w("    WITH (STATE = ON);\n")
	g.w("    PRINT N'Created database audit specification " + lit(bracket(dbSpecName)) + ".';\nEND\nELSE\nBEGIN\n")
	g.w("    PRINT N'Reusing database audit specification ' + QUOTENAME(@spec_name);\n")
	g.w("    DECLARE @object_id int = OBJECT_ID(N'sys.xp_cmdshell');\n")
	g.w("    IF @object_id IS NULL\n        THROW 50008, N'sys.xp_cmdshell is not visible in master. No audit changes made.', 1;\n")
	g.w("    DECLARE @alter nvarchar(max) = N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name);\n")
	g.w("    IF NOT EXISTS (SELECT 1 FROM sys.database_audit_specification_details\n")
	g.w("                   WHERE database_specification_id = @spec_id\n")
	g.w("                     AND class_desc = N'OBJECT' AND major_id = @object_id AND minor_id = 0\n")
	g.w("                     AND audited_principal_id = DATABASE_PRINCIPAL_ID(N'public')\n")
	g.w("                     AND audit_action_name = N'EXECUTE')\n")
	g.w("    BEGIN\n")
	g.w("        BEGIN TRY\n")
	g.w("            IF @was_enabled = 1\n")
	g.w("                EXEC (@alter + N' WITH (STATE = OFF);');\n")
	g.w("            EXEC (@alter + N' ADD (EXECUTE ON OBJECT::sys.xp_cmdshell BY public);');\n")
	g.w("        END TRY\n")
	g.w("        BEGIN CATCH\n")
	g.w("            IF @was_enabled = 1 AND EXISTS (\n")
	g.w("                SELECT 1 FROM sys.database_audit_specifications\n")
	g.w("                WHERE database_specification_id = @spec_id AND audit_guid = @audit_guid\n")
	g.w("                  AND name = @spec_name AND is_state_enabled = 0)\n")
	g.w("                EXEC (@alter + N' WITH (STATE = ON);');\n")
	g.w("            THROW;\n")
	g.w("        END CATCH;\n")
	g.w("        EXEC (@alter + N' WITH (STATE = ON);');\n")
	g.w("    END\n")
	g.w("    ELSE IF @was_enabled = 0\n")
	g.w("        EXEC (@alter + N' WITH (STATE = ON);');\n")
	g.w("END;\nGO\n")
	return nil
}

// sensitivityStep adds the SQL Server 2019+ group to an existing specification.
// The group name only appears inside dynamic SQL, so older servers never parse
// it. The specification state is restored even when the ADD fails.
func (g *scriptGen) sensitivityStep(spec string) {
	g.w("\n-- ----- Section 1b: " + sensitivityGroup + " (SQL Server 2019+ only) -----\n")
	g.w("IF TRY_CONVERT(int, PARSENAME(CONVERT(nvarchar(128), SERVERPROPERTY(N'ProductVersion')), 4)) >= 15\nBEGIN\n")
	g.w("    IF NOT EXISTS (SELECT 1\n        FROM sys.server_audit_specifications AS s\n")
	g.w("        JOIN sys.server_audit_specification_details AS d ON d.server_specification_id = s.server_specification_id\n")
	g.w("        WHERE s.name = " + nlit(serverSpecName) + " AND d.audit_action_name = N'" + sensitivityGroup + "')\n    BEGIN\n")
	g.w("        DECLARE @was_enabled bit = (SELECT is_state_enabled FROM sys.server_audit_specifications WHERE name = " + nlit(serverSpecName) + ");\n")
	g.w("        BEGIN TRY\n")
	g.w("            IF @was_enabled = 1\n                EXEC (N'ALTER SERVER AUDIT SPECIFICATION " + lit(spec) + " WITH (STATE = OFF);');\n")
	g.w("            EXEC (N'ALTER SERVER AUDIT SPECIFICATION " + lit(spec) + " ADD (" + sensitivityGroup + ");');\n")
	g.w("        END TRY\n        BEGIN CATCH\n")
	g.w("            IF @was_enabled = 1 AND EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = " + nlit(serverSpecName) + " AND is_state_enabled = 0)\n")
	g.w("                EXEC (N'ALTER SERVER AUDIT SPECIFICATION " + lit(spec) + " WITH (STATE = ON);');\n")
	g.w("            THROW;\n        END CATCH;\n")
	g.w("        IF @was_enabled = 1\n            EXEC (N'ALTER SERVER AUDIT SPECIFICATION " + lit(spec) + " WITH (STATE = ON);');\n")
	g.w("        PRINT N'Added " + sensitivityGroup + " to " + lit(spec) + ".';\n    END\n")
	g.w("    ELSE\n        PRINT N'" + sensitivityGroup + " is already present.';\nEND\nELSE\n")
	g.w("    PRINT N'Skipped " + sensitivityGroup + ": it requires SQL Server 2019 or later.';\nGO\n")
}

var dbActions = map[string]bool{"SELECT": true, "INSERT": true, "UPDATE": true, "DELETE": true, "EXECUTE": true}

func genDatabaseSpec(g *scriptGen) error {
	dbs := splitList(g.opt("databases"))
	if len(dbs) == 0 {
		return errors.New("databases is required: list at least one database")
	}
	for _, d := range dbs {
		if err := checkIdentifier("database name", d); err != nil {
			return err
		}
	}
	schema := g.opt("schema")
	if schema == "" {
		schema = "dbo"
	}
	if err := checkIdentifier("schema", schema); err != nil {
		return err
	}
	actionList := splitList(g.opt("actions"))
	if len(actionList) == 0 {
		actionList = []string{"INSERT", "UPDATE", "DELETE"}
	}
	var actions []string
	for _, a := range actionList {
		a = strings.ToUpper(a)
		if !dbActions[a] {
			return fmt.Errorf("unknown action %q (allowed: SELECT, INSERT, UPDATE, DELETE, EXECUTE)", a)
		}
		actions = append(actions, a)
	}
	spec := bracket(dbSpecName)

	g.w("-- Requires the server audit " + bracket(auditName) + " (server-audit script).\n")
	g.w("-- A database that cannot be opened is skipped (NOEXEC) and reported.\n\n")
	for _, db := range dbs {
		g.section("Database " + commentText(bracket(db)))
		g.w("SET NOEXEC OFF;\nUSE " + bracket(db) + ";\nGO\n")
		g.w("IF DB_ID(" + nlit(db) + ") IS NULL OR DB_ID() <> DB_ID(" + nlit(db) + ")\nBEGIN\n")
		g.w("    PRINT N'Cannot use database " + lit(db) + "; skipping it.';\n    SET NOEXEC ON;\nEND\nGO\n")
		g.w("IF NOT EXISTS (SELECT 1 FROM sys.database_audit_specifications WHERE name = " + nlit(dbSpecName) + ")\nBEGIN\n")
		g.w("    CREATE DATABASE AUDIT SPECIFICATION " + spec + "\n    FOR SERVER AUDIT " + bracket(auditName) + "\n")
		for i, a := range actions {
			sep := ","
			if i == len(actions)-1 {
				sep = ""
			}
			g.w("        ADD (" + a + " ON SCHEMA::" + bracket(schema) + " BY [public])" + sep + "\n")
		}
		g.w("    WITH (STATE = ON);\n    PRINT N'Created " + lit(spec) + " in " + lit(db) + ".';\nEND\nELSE\n")
		g.w("    PRINT N'" + lit(spec) + " already exists in " + lit(db) + "; use the verify script to review it.';\nGO\n")
		g.w("SET NOEXEC OFF;\nGO\n\n")
	}
	return nil
}

func genAgentPermissions(g *scriptGen) error {
	login, sqlAuth := g.opt("service_account"), g.inst.SQLAuth == "sql"
	label := "service_account"
	if sqlAuth {
		login, label = g.inst.SQLUsername, "sql_username"
	} else if login == "" {
		login = defaultSvcAccount
	}
	if err := checkIdentifier(label, login); err != nil {
		return err
	}
	g.w("-- Permission: VIEW SERVER SECURITY AUDIT on SQL Server 2022 (major version 16) and\n")
	g.w("-- later; CONTROL SERVER on older versions (they have no narrower permission).\n")
	g.w("-- Table inventory: CONNECT ANY DATABASE and VIEW ANY DEFINITION on 2022 and later\n")
	g.w("-- (CONTROL SERVER already covers both on older versions).\n")
	if sqlAuth {
		g.w("-- The password below is a placeholder: the stored password is never written here.\n")
		g.w("-- Replace it with a strong password, then set the same one in agent.conf (SQL_PASSWORD).\n")
	}
	g.w("USE [master];\nGO\n\n")
	g.w("DECLARE @login sysname = " + nlit(login) + ";\nDECLARE @sql nvarchar(max);\n")
	if sqlAuth {
		g.w("DECLARE @password nvarchar(128) = N'" + passwordMarker + "';\n")
	}
	g.w("\n")
	g.section("Section 1: login")
	g.w("IF NOT EXISTS (SELECT 1 FROM sys.server_principals WHERE name = @login)\nBEGIN\n")
	if sqlAuth {
		g.w("    IF @password LIKE N'<<%>>'\n        THROW 50002, N'Edit @password in this script before running it.', 1;\n")
		g.w("    SET @sql = N'CREATE LOGIN ' + QUOTENAME(@login) + N' WITH PASSWORD = N''' + REPLACE(@password, N'''', N'''''') + N''', CHECK_POLICY = ON;';\n")
	} else {
		g.w("    SET @sql = N'CREATE LOGIN ' + QUOTENAME(@login) + N' FROM WINDOWS;';\n")
	}
	g.w("    EXEC (@sql);\n    PRINT N'Created login.';\nEND\nELSE\n    PRINT N'Login already exists.';\n\n")
	g.section("Section 2: permission to read the audit")
	g.w("DECLARE @major int = TRY_CONVERT(int, SERVERPROPERTY('ProductMajorVersion'));\n")
	g.w("IF @major >= 16\n    SET @sql = N'GRANT VIEW SERVER SECURITY AUDIT TO ' + QUOTENAME(@login) + N';';\nELSE\n")
	g.w("    SET @sql = N'GRANT CONTROL SERVER TO ' + QUOTENAME(@login) + N';';\n")
	g.w("EXEC (@sql);\n\n")
	g.section("Section 3: VIEW SERVER STATE (audit health)")
	g.w("-- The agent reads sys.dm_server_audit_status and sys.dm_os_enumerate_fixed_drives.\n")
	g.w("-- Skipped when already granted, or implied by CONTROL SERVER.\n")
	g.w("IF NOT EXISTS (SELECT 1 FROM sys.server_permissions AS p\n")
	g.w("    JOIN sys.server_principals AS sp ON sp.principal_id = p.grantee_principal_id\n")
	g.w("    WHERE sp.name = @login AND p.permission_name IN (N'VIEW SERVER STATE', N'CONTROL SERVER') AND p.state IN ('G', 'W'))\n")
	g.w("BEGIN\n    SET @sql = N'GRANT VIEW SERVER STATE TO ' + QUOTENAME(@login) + N';';\n    EXEC (@sql);\nEND\n\n")
	g.section("Section 4: table inventory of every database")
	g.w("-- CONNECT ANY DATABASE lets the agent enter each database, including new ones.\n")
	g.w("-- VIEW ANY DEFINITION exposes metadata of the whole server: table, column and\n")
	g.w("-- classification names, and also the source code of views, stored procedures,\n")
	g.w("-- functions and triggers, and the definitions of logins, linked servers and other\n")
	g.w("-- server objects (not passwords). It does not grant reading table data.\n")
	g.w("IF @major >= 16\nBEGIN\n")
	g.w("    SET @sql = N'GRANT CONNECT ANY DATABASE TO ' + QUOTENAME(@login) + N';';\n    EXEC (@sql);\n")
	g.w("    SET @sql = N'GRANT VIEW ANY DEFINITION TO ' + QUOTENAME(@login) + N';';\n    EXEC (@sql);\n")
	g.w("END\nGO\n")
	return nil
}

func genVerify(g *scriptGen) error {
	a := nlit(auditName)
	g.w("-- Read-only: only catalog views and functions are queried.\nUSE [master];\nGO\n\n")
	g.section("1. Server audit")
	g.w("SELECT name, is_state_enabled, type_desc, queue_delay, on_failure_desc FROM sys.server_audits WHERE name = " + a + ";\n")
	g.w("SELECT name, log_file_path, max_file_size AS max_file_size_mb, max_rollover_files, reserve_disk_space FROM sys.server_file_audits WHERE name = " + a + ";\n\n")
	g.section("2. Server audit specification and its groups")
	g.w("SELECT s.name, s.is_state_enabled, d.audit_action_name AS group_name\n")
	g.w("FROM sys.server_audit_specifications AS s\n")
	g.w("LEFT JOIN sys.server_audit_specification_details AS d ON d.server_specification_id = s.server_specification_id\n")
	g.w("WHERE s.name = " + nlit(serverSpecName) + "\nORDER BY d.audit_action_name;\n")
	g.w("-- SENSITIVITY_CLASSIFICATION_CHANGE_GROUP is only expected on SQL Server 2019+ (major version 15).\n")
	g.w("SELECT TRY_CONVERT(int, PARSENAME(CONVERT(nvarchar(128), SERVERPROPERTY(N'ProductVersion')), 4)) AS server_major_version,\n")
	g.w("       CASE WHEN TRY_CONVERT(int, PARSENAME(CONVERT(nvarchar(128), SERVERPROPERTY(N'ProductVersion')), 4)) >= 15 THEN 1 ELSE 0 END AS sensitivity_classification_supported;\n\n")
	g.section("3. Database audit specifications (every online database)")
	g.w("CREATE TABLE #db_specs (database_name sysname, spec_name sysname, is_state_enabled bit, action_name nvarchar(60) NULL, class_desc nvarchar(60) NULL);\n")
	g.w("DECLARE @db sysname, @sql nvarchar(max);\n")
	g.w("DECLARE dbs CURSOR LOCAL STATIC READ_ONLY FOR SELECT name FROM sys.databases WHERE state_desc = N'ONLINE' ORDER BY name;\n")
	g.w("OPEN dbs;\nFETCH NEXT FROM dbs INTO @db;\nWHILE @@FETCH_STATUS = 0\nBEGIN\n")
	g.w("    SET @sql = N'INSERT INTO #db_specs SELECT ' + QUOTENAME(@db, '''') + N', s.name, s.is_state_enabled, d.audit_action_name, d.class_desc'\n")
	g.w("        + N' FROM ' + QUOTENAME(@db) + N'.sys.database_audit_specifications AS s'\n")
	g.w("        + N' LEFT JOIN ' + QUOTENAME(@db) + N'.sys.database_audit_specification_details AS d ON d.database_specification_id = s.database_specification_id'\n")
	g.w("        + N' WHERE s.name = " + lit(nlit(dbSpecName)[1:]) + ";';\n")
	g.w("    BEGIN TRY\n        EXEC sys.sp_executesql @sql;\n    END TRY\n    BEGIN CATCH\n        PRINT N'Skipped ' + @db + N': ' + ERROR_MESSAGE();\n    END CATCH\n")
	g.w("    FETCH NEXT FROM dbs INTO @db;\nEND\nCLOSE dbs;\nDEALLOCATE dbs;\n")
	g.w("SELECT database_name, spec_name, is_state_enabled, action_name, class_desc FROM #db_specs ORDER BY database_name, action_name;\nGO\n\n")
	g.section("4. Runtime status")
	g.w("SELECT name, status_desc, status_time, audit_file_path, audit_file_size FROM sys.dm_server_audit_status WHERE name = " + a + ";\n\n")
	g.section("5. Newest recorded event")
	g.w("DECLARE @path nvarchar(4000) = (SELECT log_file_path FROM sys.server_file_audits WHERE name = " + a + ");\n")
	g.w("IF @path IS NULL\n    PRINT N'The server audit does not exist, so there is no event time.';\nELSE\nBEGIN\n")
	g.w("    DECLARE @pattern nvarchar(4000) = CASE WHEN RIGHT(@path, 1) IN (N'\\', N'/') THEN @path ELSE @path + N'\\' END + N'*.sqlaudit';\n")
	g.w("    BEGIN TRY\n        SELECT MAX(event_time) AS newest_event_time_utc FROM sys.fn_get_audit_file(@pattern, DEFAULT, DEFAULT);\n    END TRY\n")
	g.w("    BEGIN CATCH\n        SELECT ERROR_NUMBER() AS error_number, ERROR_MESSAGE() AS error_message;\n    END CATCH\nEND\nGO\n")
	return nil
}

func genRollback(g *scriptGen) error {
	spec, audit := bracket(serverSpecName), bracket(auditName)
	g.w("-- Part 1 only switches things off (safe, reversible with the other scripts).\n")
	g.w("-- Part 2 is commented out: read the WARNING there before you uncomment anything.\n")
	g.w("USE [master];\nGO\n\n")
	g.section("Part 1: switch off")
	g.w("IF EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = " + nlit(serverSpecName) + " AND is_state_enabled = 1)\n")
	g.w("    ALTER SERVER AUDIT SPECIFICATION " + spec + " WITH (STATE = OFF);\nGO\n\n")
	g.w("DECLARE @db sysname, @sql nvarchar(max);\n")
	g.w("DECLARE dbs CURSOR LOCAL STATIC READ_ONLY FOR SELECT name FROM sys.databases WHERE state_desc = N'ONLINE';\n")
	g.w("OPEN dbs;\nFETCH NEXT FROM dbs INTO @db;\nWHILE @@FETCH_STATUS = 0\nBEGIN\n")
	g.w("    SET @sql = N'USE ' + QUOTENAME(@db) + N'; IF EXISTS (SELECT 1 FROM sys.database_audit_specifications WHERE name = " + lit(nlit(dbSpecName)[1:]) + " AND is_state_enabled = 1) ALTER DATABASE AUDIT SPECIFICATION " + bracket(dbSpecName) + " WITH (STATE = OFF);';\n")
	g.w("    BEGIN TRY\n        EXEC (@sql);\n    END TRY\n    BEGIN CATCH\n        PRINT N'Skipped ' + @db + N': ' + ERROR_MESSAGE();\n    END CATCH\n")
	g.w("    FETCH NEXT FROM dbs INTO @db;\nEND\nCLOSE dbs;\nDEALLOCATE dbs;\nGO\n\n")
	g.w("IF EXISTS (SELECT 1 FROM sys.server_audits WHERE name = " + nlit(auditName) + " AND is_state_enabled = 1)\n")
	g.w("    ALTER SERVER AUDIT " + audit + " WITH (STATE = OFF);\nGO\n\n")
	g.section("Part 2: permanent removal (commented out)")
	g.w("-- WARNING: removing the audit deletes the audit configuration, and audit evidence\n")
	g.w("-- may stop being collected. Existing audit files are not deleted, but nothing new\n")
	g.w("-- is written. Do this only with approval and after copying the audit files.\n")
	g.w("-- To proceed, uncomment (remove the comment markers around) the block below.\n")
	g.w("/*\n")
	g.w("DECLARE @db sysname, @sql nvarchar(max);\n")
	g.w("DECLARE dbs CURSOR LOCAL STATIC READ_ONLY FOR SELECT name FROM sys.databases WHERE state_desc = N'ONLINE';\n")
	g.w("OPEN dbs;\nFETCH NEXT FROM dbs INTO @db;\nWHILE @@FETCH_STATUS = 0\nBEGIN\n")
	g.w("    SET @sql = N'USE ' + QUOTENAME(@db) + N'; IF EXISTS (SELECT 1 FROM sys.database_audit_specifications WHERE name = " + lit(nlit(dbSpecName)[1:]) + ") BEGIN ALTER DATABASE AUDIT SPECIFICATION " + bracket(dbSpecName) + " WITH (STATE = OFF); DROP DATABASE AUDIT SPECIFICATION " + bracket(dbSpecName) + "; END';\n")
	g.w("    EXEC (@sql);\n    FETCH NEXT FROM dbs INTO @db;\nEND\nCLOSE dbs;\nDEALLOCATE dbs;\nGO\n\n")
	g.w("IF EXISTS (SELECT 1 FROM sys.server_audit_specifications WHERE name = " + nlit(serverSpecName) + ")\nBEGIN\n")
	g.w("    ALTER SERVER AUDIT SPECIFICATION " + spec + " WITH (STATE = OFF);\n    DROP SERVER AUDIT SPECIFICATION " + spec + ";\nEND\nGO\n\n")
	g.w("IF EXISTS (SELECT 1 FROM sys.server_audits WHERE name = " + nlit(auditName) + ")\nBEGIN\n")
	g.w("    ALTER SERVER AUDIT " + audit + " WITH (STATE = OFF);\n    DROP SERVER AUDIT " + audit + ";\nEND\nGO\n")
	g.w("*/\n")
	return nil
}

// setupSQLAuditScript is the bundle's setup-sql-audit.sql: the server-audit
// script followed by the server-spec script. An instance without an audit
// path keeps the sqlcmd variable $(AUDIT_DIR) for the folder.
func setupSQLAuditScript(inst Instance, now time.Time) string {
	parts := make([]string, 0, 2)
	for _, name := range []string{"server-audit", "server-spec"} {
		var d scriptDef
		for _, c := range scriptDefs {
			if c.info.Name == name {
				d = c
			}
		}
		g := &scriptGen{inst: inst, info: d.info, now: now.UTC()}
		if name == "server-audit" && inst.AuditPath == "" {
			g.auditDirLiteral = "$(AUDIT_DIR)"
		}
		g.header()
		// Without options neither generator can fail.
		_ = d.gen(g)
		parts = append(parts, g.b.String())
	}
	return strings.Join(parts, "\n")
}
