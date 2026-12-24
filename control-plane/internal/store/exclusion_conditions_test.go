package store

import (
	"context"
	"slices"
	"testing"
	"time"
)

// An account is called administrator only for evidence an ordinary application
// account does not produce.
func TestPreviewAdminAccountNeedsAdministrativeEvidence(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	n := 0
	add := func(principal, category, action string) {
		n++
		exEvent(t, s, n, "i1", time.Hour, principal, action, nil, nil, nil, nil)
		if _, err := s.db.Exec(`UPDATE audit_events SET category = ? WHERE action = ? AND principal = ?`, category, action, principal); err != nil {
			t.Fatal(err)
		}
	}
	// Plain activity, including what is categorised admin or permission.
	for _, action := range []string{"BATCH_STARTED", "BATCH_COMPLETED", "SENSITIVE_BATCH_COMPLETED",
		"TRANSACTION_COMMIT", "STATEMENT_ROLLBACK", "VIEW_SERVER_STATE", "USER_DEFINED_AUDIT", "OPEN_MASTER_KEY"} {
		add("app", "admin", action)
	}
	add("app", "dml", "RPC_COMPLETED")
	add("app", "permission", "CHANGE_OWN_PASSWORD")
	add("app", "permission", "RESET_OWN_PASSWORD")
	add("app", "permission", "IMPERSONATE")

	add("granter", "permission", "GRANT")
	add("granter", "admin", "BATCH_COMPLETED")
	add("operator", "admin", "BACKUP")
	add("sysop", "admin", "ALTER_SERVER_STATE")

	p, err := s.previewForTest(ctx, "principal", "*", "", "24h", exNow)
	if err != nil {
		t.Fatal(err)
	}
	var admin ExclusionWarning
	for _, w := range p.Warnings {
		if w.Code == ExclusionWarnAdminAccount {
			admin = w
		}
	}
	if want := []string{"granter", "operator", "sysop"}; !slices.Equal(admin.Accounts, want) {
		t.Fatalf("admin accounts = %v, want %v", admin.Accounts, want)
	}
	// The count is every hidden event of those accounts.
	if admin.Count != 4 {
		t.Fatalf("admin count = %d, want 4", admin.Count)
	}
}
