package factory

import (
	"fmt"
	"strings"
	"time"
)

// GenerateRowCountsScript renders the idempotent T-SQL a DBA runs in the target
// database to turn on BATCH_COMPLETED_GROUP row counts (batch-row-counts S1,
// contract v0.1.48). It reuses the database audit specification bound to
// SqlAuditPlatform when present, else creates SqlAuditPlatform_DB.
func GenerateRowCountsScript(inst Instance, database string, now time.Time) (string, error) {
	if err := checkIdentifier("database name", database); err != nil {
		return "", &ValidationError{Err: err}
	}
	g := &scriptGen{
		inst: inst,
		info: ScriptInfo{
			Name:        "row-counts",
			Title:       "Enable row counts in a database",
			Description: "Adds BATCH_COMPLETED_GROUP to the database audit specification bound to SqlAuditPlatform. Idempotent: safe to run more than once.",
		},
		now: now.UTC(),
	}
	g.header()
	spec, audit, db := bracket(dbSpecName), bracket(auditName), bracket(database)
	g.w("-- Cost: BATCH_COMPLETED_GROUP records one event per batch (and RPC call) of every\n")
	g.w("-- session whose current database is this one, including connect-time SET/USE batches\n")
	g.w("-- and other applications. The event keeps the full statement text, literals included.\n")
	g.w("-- The product agent login lacks ALTER ANY DATABASE AUDIT: a DBA must run this script.\n")
	g.w("-- Disabling the console toggle removes only the platform row; the SQL group stays\n")
	g.w("-- until the DBA removes it with ALTER DATABASE AUDIT SPECIFICATION ... DROP (BATCH_COMPLETED_GROUP).\n\n")
	g.section("Use the target database")
	g.w("USE " + db + ";\nGO\n")
	g.w("IF DB_ID(N'" + lit(database) + "') IS NULL OR DB_ID() <> DB_ID(N'" + lit(database) + "')\n")
	g.w("    THROW 50003, N'Cannot use database " + lit(db) + ". No audit changes made.', 1;\nGO\n\n")
	g.w("DECLARE @audit_guid uniqueidentifier = (SELECT audit_guid FROM sys.server_audits WHERE name = " + nlit(auditName) + ");\n")
	g.w("IF NOT EXISTS (SELECT 1 FROM sys.server_audits WHERE name = " + nlit(auditName) + ")\n")
	g.w("    THROW 50001, N'Server audit " + bracket(auditName) + " does not exist. Run the server-audit script first.', 1;\n")
	g.w("IF @audit_guid IS NULL\n")
	g.w("    THROW 50004, N'Server audit is missing or not visible. Check the server-audit script and permissions.', 1;\n\n")
	g.w("IF EXISTS (SELECT 1 FROM sys.database_audit_specifications\n")
	g.w("           WHERE name = " + nlit(dbSpecName) + " AND (audit_guid IS NULL OR audit_guid <> @audit_guid))\n")
	g.w("BEGIN\n")
	g.w("    IF EXISTS (SELECT 1 FROM sys.database_audit_specifications\n")
	g.w("               WHERE name = " + nlit(dbSpecName) + " AND is_state_enabled = 1)\n")
	g.w("        ALTER DATABASE AUDIT SPECIFICATION " + spec + " WITH (STATE = OFF);\n")
	g.w("    DROP DATABASE AUDIT SPECIFICATION " + spec + ";\n")
	g.w("    PRINT N'Dropped database audit specification " + lit(spec) + " in " + lit(db) + " bound to a previous server audit.';\n")
	g.w("END\n\n")
	g.section("Reuse the specification bound to the audit, or create it")
	g.w("DECLARE @spec_id int, @spec_name sysname, @was_enabled bit;\n")
	g.w("SELECT @spec_id = database_specification_id, @spec_name = name, @was_enabled = is_state_enabled\n")
	g.w("FROM sys.database_audit_specifications WHERE audit_guid = @audit_guid;\n\n")
	g.w("IF @spec_id IS NULL\nBEGIN\n")
	g.w("    CREATE DATABASE AUDIT SPECIFICATION " + spec + "\n")
	g.w("    FOR SERVER AUDIT " + audit + "\n")
	g.w("        ADD (BATCH_COMPLETED_GROUP)\n")
	g.w("    WITH (STATE = ON);\n")
	g.w("    PRINT N'Created database audit specification " + lit(spec) + " in " + lit(db) + " with BATCH_COMPLETED_GROUP.';\nEND\nELSE\nBEGIN\n")
	g.w("    PRINT N'Reusing database audit specification ' + QUOTENAME(@spec_name);\n")
	g.w("    DECLARE @alter nvarchar(max) = N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name);\n")
	g.w("    IF NOT EXISTS (SELECT 1 FROM sys.database_audit_specification_details\n")
	g.w("                   WHERE database_specification_id = @spec_id\n")
	g.w("                     AND audit_action_name = N'BATCH_COMPLETED_GROUP')\n")
	g.w("    BEGIN\n")
	g.w("        BEGIN TRY\n")
	g.w("            IF @was_enabled = 1\n")
	g.w("                EXEC (@alter + N' WITH (STATE = OFF);');\n")
	g.w("            EXEC (@alter + N' ADD (BATCH_COMPLETED_GROUP);');\n")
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
	g.w("        PRINT N'Added BATCH_COMPLETED_GROUP to ' + QUOTENAME(@spec_name) + N'.';\n")
	g.w("    END\n")
	g.w("    ELSE\n")
	g.w("    BEGIN\n")
	g.w("        PRINT N'BATCH_COMPLETED_GROUP is already present in ' + QUOTENAME(@spec_name) + N'.';\n")
	g.w("        IF @was_enabled = 0\n")
	g.w("            EXEC (@alter + N' WITH (STATE = ON);');\n")
	g.w("    END\n")
	g.w("END;\nGO\n")
	body := g.b.String()
	if strings.TrimSpace(body) == "" {
		return "", fmt.Errorf("generate row counts script: empty script")
	}
	return body, nil
}

// ValidateRowCountDatabase validates a database name for the row-counts API
// (same identifier rules as the generated scripts).
func ValidateRowCountDatabase(database string) error {
	return checkIdentifier("database name", database)
}
