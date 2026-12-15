package svc

import (
	"strings"
	"testing"
)

func TestRequirePrivilegesMessageWhenNotElevated(t *testing.T) {
	if isElevated() {
		t.Skip("test process is elevated")
	}
	err := requirePrivileges()
	if err == nil {
		t.Fatal("requirePrivileges accepted a non-elevated process")
	}
	msg := strings.ToLower(err.Error())
	if !strings.Contains(msg, "administrator") && !strings.Contains(msg, "root") {
		t.Fatalf("privilege error is not clear about admin/root: %v", err)
	}
}
