package factory

import (
	"errors"
	"fmt"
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

// GenerateTableAuditScript renders an idempotent DATABASE AUDIT SPECIFICATION
// script for one database that creates or updates tableSpecName with the
// followed tables and their actions. Tables and actions are sorted so the
// output is deterministic.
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
	g.w("-- Labels are platform metadata and are not written into SQL Server.\n\n")
	g.section("Database " + commentText(bracket(database)))
	g.w("USE " + bracket(database) + ";\nGO\n")
	g.w("IF DB_ID(" + nlit(database) + ") IS NULL OR DB_ID() <> DB_ID(" + nlit(database) + ")\nBEGIN\n")
	g.w("    THROW 50003, N'Database " + lit(database) + " does not exist.', 1;\nEND\nGO\n")

	spec := bracket(tableSpecName)
	g.w("IF NOT EXISTS (SELECT 1 FROM sys.database_audit_specifications WHERE name = " + nlit(tableSpecName) + ")\nBEGIN\n")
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
	g.w("    DECLARE @wanted TABLE (schema_name sysname NOT NULL, table_name sysname NOT NULL, action_name sysname NOT NULL);\n")
	g.w("    INSERT INTO @wanted (schema_name, table_name, action_name) VALUES\n")
	var values []string
	for _, sp := range specs {
		for _, action := range sp.actions {
			values = append(values, "("+nlit(sp.schema)+", "+nlit(sp.table)+", "+nlit(action)+")")
		}
	}
	for i, value := range values {
		sep := ","
		if i == len(values)-1 {
			sep = ";"
		}
		g.w("        " + value + sep + "\n")
	}
	g.w("    DECLARE @schema sysname, @table sysname, @action sysname, @sql nvarchar(max);\n")
	g.w("    DECLARE missing_actions CURSOR LOCAL STATIC READ_ONLY FOR\n")
	g.w("        SELECT w.schema_name, w.table_name, w.action_name FROM @wanted AS w\n")
	g.w("        WHERE NOT EXISTS (SELECT 1\n")
	g.w("            FROM sys.database_audit_specifications AS s\n")
	g.w("            JOIN sys.database_audit_specification_details AS d ON d.database_specification_id = s.database_specification_id\n")
	g.w("            WHERE s.name = " + nlit(tableSpecName) + " AND d.audit_action_name = w.action_name\n")
	g.w("              AND d.class_desc = N'OBJECT'\n")
	g.w("              AND d.major_id = OBJECT_ID(QUOTENAME(w.schema_name) + N'.' + QUOTENAME(w.table_name)));\n")
	g.w("    OPEN missing_actions;\n    FETCH NEXT FROM missing_actions INTO @schema, @table, @action;\n")
	g.w("    IF @@FETCH_STATUS = 0\n    BEGIN\n")
	g.w("        ALTER DATABASE AUDIT SPECIFICATION " + spec + " WITH (STATE = OFF);\n")
	g.w("        WHILE @@FETCH_STATUS = 0\n        BEGIN\n")
	g.w("            SET @sql = N'ALTER DATABASE AUDIT SPECIFICATION " + spec + " ADD (' + @action\n")
	g.w("                + N' ON ' + QUOTENAME(@schema) + N'.' + QUOTENAME(@table) + N' BY public);';\n")
	g.w("            EXEC (@sql);\n            FETCH NEXT FROM missing_actions INTO @schema, @table, @action;\n        END\n")
	g.w("        ALTER DATABASE AUDIT SPECIFICATION " + spec + " WITH (STATE = ON);\n")
	g.w("        PRINT N'Added the missing actions to " + lit(spec) + ".';\n    END\n")
	g.w("    ELSE\n    BEGIN\n        PRINT N'" + lit(spec) + " already has every requested action.';\n")
	g.w("        IF EXISTS (SELECT 1 FROM sys.database_audit_specifications WHERE name = " + nlit(tableSpecName) + " AND is_state_enabled = 0)\n")
	g.w("            ALTER DATABASE AUDIT SPECIFICATION " + spec + " WITH (STATE = ON);\n    END\n")
	g.w("    CLOSE missing_actions;\n    DEALLOCATE missing_actions;\nEND\nGO\n")
	return g.b.String(), nil
}
