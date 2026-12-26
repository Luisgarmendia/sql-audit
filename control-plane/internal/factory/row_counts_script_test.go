package factory

import (
	"regexp"
	"strings"
	"testing"
)

// The generated script must be executable as T-SQL: sqlcmd runs each batch
// separated by GO on its own, and T-SQL variables do not survive a batch.
// Every batch that references @audit_guid must declare it in that same batch.
func TestRowCountsScriptAuditGuidDeclaredInEveryBatch(t *testing.T) {
	script, err := GenerateRowCountsScript(scriptInst(), "AppDb", scriptNow)
	if err != nil {
		t.Fatal(err)
	}
	goLine := regexp.MustCompile(`(?m)^\s*GO\s*$`)
	batches := goLine.Split(script, -1)
	if len(batches) < 2 {
		t.Fatalf("script has no GO separators:\n%s", script)
	}
	declare := regexp.MustCompile(`(?i)\bDECLARE\s+@audit_guid\b`)
	use := regexp.MustCompile(`(?i)@audit_guid\b`)
	sawUse := false
	for i, batch := range batches {
		code := stripComments(batch)
		if use.MatchString(code) {
			sawUse = true
			if !declare.MatchString(code) {
				t.Errorf("batch %d references @audit_guid without DECLARE in the same batch:\n%s", i+1, batch)
			}
		}
	}
	if !sawUse {
		t.Fatalf("script does not reference @audit_guid:\n%s", script)
	}
	if !strings.Contains(script, "BATCH_COMPLETED_GROUP") || !strings.Contains(script, "USE [AppDb]") {
		t.Errorf("script missing required recipe:\n%s", script)
	}
}

func TestRowCountsScriptReplacesStaleSpecification(t *testing.T) {
	script, err := GenerateRowCountsScript(scriptInst(), "AppDb", scriptNow)
	if err != nil {
		t.Fatal(err)
	}
	code := strings.ToUpper(stripComments(script))
	for _, want := range []string{
		"WHERE NAME = N'SQLAUDITPLATFORM_DB' AND (AUDIT_GUID IS NULL OR AUDIT_GUID <> @AUDIT_GUID))",
		"ALTER DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB] WITH (STATE = OFF);",
		"DROP DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB];",
		"FROM SYS.DATABASE_AUDIT_SPECIFICATIONS WHERE AUDIT_GUID = @AUDIT_GUID",
		"IF @SPEC_ID IS NULL",
		"CREATE DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB]",
		"ADD (BATCH_COMPLETED_GROUP)",
		"PRINT N'REUSING DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@SPEC_NAME)",
		"THROW 50001", "THROW 50003", "THROW 50004",
	} {
		if !strings.Contains(code, want) {
			t.Errorf("missing %q\n%s", want, script)
		}
	}
	if strings.Contains(code, "THROW 50005") {
		t.Error("stale specification must be dropped and recreated, not rejected with 50005")
	}
	if n := strings.Count(code, "DROP DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB];"); n != 1 {
		t.Errorf("stale-spec DROP appears %d times, want 1", n)
	}
	rest := code
	for _, step := range []string{
		"WHERE NAME = N'SQLAUDITPLATFORM_DB' AND (AUDIT_GUID IS NULL OR AUDIT_GUID <> @AUDIT_GUID))",
		"ALTER DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB] WITH (STATE = OFF);",
		"DROP DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB];",
		"FROM SYS.DATABASE_AUDIT_SPECIFICATIONS WHERE AUDIT_GUID = @AUDIT_GUID",
		"IF @SPEC_ID IS NULL",
		"CREATE DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB]",
	} {
		_, after, found := strings.Cut(rest, step)
		if !found {
			t.Fatalf("missing or out of order: %q\n%s", step, script)
		}
		rest = after
	}
}
