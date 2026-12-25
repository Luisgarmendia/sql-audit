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
