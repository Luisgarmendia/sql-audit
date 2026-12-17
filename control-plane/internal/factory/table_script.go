package factory

import (
	"errors"
	"fmt"
	"slices"
	"sort"
	"strings"
	"time"
)

// tableSpecName is the DATABASE AUDIT SPECIFICATION created by the
// followed-tables script.
const tableSpecName = "sqlaudit_tables"

// TableAuditTarget is one followed table and the actions to audit on it.
type TableAuditTarget struct {
	SchemaName string
	TableName  string
	Actions    []string
}

type tableAuditSpec struct {
	schema  string
	table   string
	actions []string
}

var tableAuditActions = map[string]bool{
	"SELECT": true,
	"INSERT": true,
	"UPDATE": true,
	"DELETE": true,
}

func normalizeTableAuditActions(actions []string) ([]string, error) {
	if len(actions) == 0 {
		return nil, errors.New("actions must not be empty")
	}
	seen := make(map[string]bool, len(actions))
	out := make([]string, 0, len(actions))
	for _, action := range actions {
		action = strings.ToUpper(strings.TrimSpace(action))
		if !tableAuditActions[action] {
			return nil, fmt.Errorf("unknown action %q (allowed: SELECT, INSERT, UPDATE, DELETE)", action)
		}
		if !seen[action] {
			seen[action] = true
			out = append(out, action)
		}
	}
	sort.Strings(out)
	return out, nil
}

// GenerateTableAuditScript adds missing table actions to the database's
// specification for auditName, creating tableSpecName only when none is bound.
// Tables and actions are sorted so the output is deterministic.
func GenerateTableAuditScript(inst Instance, database string, tables []TableAuditTarget, now time.Time) (string, error) {
	if err := checkIdentifier("database name", database); err != nil {
		return "", &ValidationError{Err: err}
	}
	if len(tables) == 0 {
		return "", &ValidationError{Err: errors.New("at least one followed table is required")}
	}
	specs := make([]tableAuditSpec, 0, len(tables))
	for _, t := range tables {
		if err := checkIdentifier("schema", t.SchemaName); err != nil {
			return "", &ValidationError{Err: err}
		}
		if err := checkIdentifier("table name", t.TableName); err != nil {
			return "", &ValidationError{Err: err}
		}
		actions, err := normalizeTableAuditActions(t.Actions)
		if err != nil {
			return "", &ValidationError{Err: err}
		}
		specs = append(specs, tableAuditSpec{schema: t.SchemaName, table: t.TableName, actions: actions})
	}
	sort.Slice(specs, func(i, j int) bool {
		if specs[i].schema != specs[j].schema {
			return specs[i].schema < specs[j].schema
		}
		return specs[i].table < specs[j].table
	})

	info := ScriptInfo{
		Name:        "followed-tables",
		Title:       "Audit followed tables",
		Description: "Creates or updates the database audit specification that audits the followed tables and their actions.",
	}
	g := &scriptGen{inst: inst, info: info, now: now.UTC()}
	g.header()
	g.w("-- Requires the server audit " + bracket(auditName) + " (server-audit script).\n")
	g.w("-- Additive only: removing a follow or action does not remove any SQL Server audit rules.\n")
	g.w("-- Reuses and enables the specification bound to this audit (including " + bracket(dbSpecName) + ").\n")
	g.w("-- Adding actions briefly pauses that specification. Review all its rules before running.\n")
	g.w("-- Labels are platform metadata and are not written into SQL Server.\n\n")
	g.section("Database " + commentText(bracket(database)))
	// A client can continue with the next batch after a failed USE or THROW.
	// Keep the database check and every audit change in the same batch.
	g.w("USE " + bracket(database) + ";\n")
	g.w("IF DB_ID(" + nlit(database) + ") IS NULL OR DB_ID() <> DB_ID(" + nlit(database) + ")\n")
	g.w("    THROW 50003, N'Cannot use the requested database. No audit changes made.', 1;\n\n")
	g.w("DECLARE @audit_guid uniqueidentifier = (SELECT audit_guid FROM sys.server_audits WHERE name = " + nlit(auditName) + ");\n")
	g.w("IF @audit_guid IS NULL\n    THROW 50004, N'Server audit is missing or not visible. Check the server-audit script and permissions.', 1;\n")
	g.w("IF EXISTS (SELECT 1 FROM sys.database_audit_specifications\n")
	g.w("           WHERE name = " + nlit(tableSpecName) + " AND (audit_guid IS NULL OR audit_guid <> @audit_guid))\n")
	g.w("    THROW 50005, N'The requested specification name is bound to another server audit.', 1;\n")
	g.w("DECLARE @spec_id int, @spec_name sysname, @was_enabled bit;\n")
	g.w("SELECT @spec_id = database_specification_id, @spec_name = name, @was_enabled = is_state_enabled\n")
	g.w("FROM sys.database_audit_specifications WHERE audit_guid = @audit_guid;\n\n")

	g.w("DECLARE @wanted TABLE (schema_name sysname NOT NULL, table_name sysname NOT NULL, action_name sysname NOT NULL, object_id int NULL);\n")
	var values []string
	for _, sp := range specs {
		for _, action := range sp.actions {
			values = append(values, "("+nlit(sp.schema)+", "+nlit(sp.table)+", "+nlit(action)+")")
		}
	}
	// SQL Server limits a direct INSERT ... VALUES to 1,000 rows.
	for chunk := range slices.Chunk(values, 1000) {
		g.w("INSERT INTO @wanted (schema_name, table_name, action_name) VALUES\n    ")
		g.w(strings.Join(chunk, ",\n    ") + ";\n")
	}
	g.w("UPDATE @wanted SET object_id = OBJECT_ID(QUOTENAME(schema_name) + N'.' + QUOTENAME(table_name), N'U');\n")
	g.w("IF EXISTS (SELECT 1 FROM @wanted WHERE object_id IS NULL)\nBEGIN\n")
	g.w("    SELECT DISTINCT schema_name, table_name FROM @wanted WHERE object_id IS NULL;\n")
	g.w("    THROW 50006, N'Followed tables are missing or not visible. No audit changes made.', 1;\nEND;\n\n")

	spec := bracket(tableSpecName)
	g.w("IF @spec_id IS NULL\nBEGIN\n")
	g.w("    CREATE DATABASE AUDIT SPECIFICATION " + spec + "\n")
	g.w("    FOR SERVER AUDIT " + bracket(auditName) + "\n")
	for i, sp := range specs {
		sep := ","
		if i == len(specs)-1 {
			sep = ""
		}
		g.w("        ADD (" + strings.Join(sp.actions, ", ") + " ON " + bracket(sp.schema) + "." + bracket(sp.table) + " BY public)" + sep + "\n")
	}
	g.w("    WITH (STATE = ON);\n")
	g.w("    PRINT N'Created database audit specification " + lit(spec) + ".';\nEND\nELSE\nBEGIN\n")
	// Build a single additive ALTER before pausing the audit. Typed XML keeps
	// quoted identifiers intact on SQL Server 2016, before STRING_AGG.
	g.w(`    PRINT N'Reusing database audit specification ' + QUOTENAME(@spec_name);
    DECLARE @alter nvarchar(max) = N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name);
    DECLARE @changes nvarchar(max) = STUFF((
        SELECT N', ADD (' + w.action_name + N' ON ' + QUOTENAME(w.schema_name) + N'.' + QUOTENAME(w.table_name) + N' BY public)'
        FROM @wanted AS w
        WHERE NOT EXISTS (
            SELECT 1 FROM sys.database_audit_specification_details AS d
            WHERE d.database_specification_id = @spec_id
              AND d.class_desc = N'TABLE' AND d.major_id = w.object_id AND d.minor_id = 0
              AND d.audited_principal_id = DATABASE_PRINCIPAL_ID(N'public')
              AND d.audit_action_name = w.action_name
        )
        ORDER BY w.schema_name, w.table_name, w.action_name
        FOR XML PATH(''), TYPE
    ).value('.', 'nvarchar(max)'), 1, 1, N'');

    IF LEN(@changes) > 0
    BEGIN
        BEGIN TRY
            IF @was_enabled = 1
                EXEC (@alter + N' WITH (STATE = OFF);');
            EXEC (@alter + @changes + N';');
        END TRY
        BEGIN CATCH
            IF @was_enabled = 1 AND EXISTS (
                SELECT 1 FROM sys.database_audit_specifications
                WHERE database_specification_id = @spec_id AND audit_guid = @audit_guid
                  AND name = @spec_name AND is_state_enabled = 0)
                EXEC (@alter + N' WITH (STATE = ON);');
            THROW;
        END CATCH;
    END;
    IF LEN(@changes) > 0 OR @was_enabled = 0
        EXEC (@alter + N' WITH (STATE = ON);');
END;
GO
`)
	return g.b.String(), nil
}
