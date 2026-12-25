package factory

import (
	"slices"
	"strings"
	"testing"
)

func TestServerSpecSchemaObjectPermissionGroup(t *testing.T) {
	const group = "SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP"
	if !slices.Contains(ExpectedServerGroups("permission", 0).Required, group) {
		t.Fatalf("expected permission groups miss %s", group)
	}
	if slices.Contains(ExpectedServerGroups("login,ddl,dml,admin", 0).Required, group) {
		t.Fatalf("%s must only be required with permission", group)
	}
	out := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "permission"})
	if !slices.Contains(createServerSpecGroups(t, out), group) {
		t.Errorf("CREATE list misses %s", group)
	}
	if n := strings.Count(out, "("+nlit(group)+")"); n != 1 {
		t.Errorf("@wanted has %s %d times, want 1", group, n)
	}
	other := gen(t, scriptInst(), "server-spec", map[string]string{"categories": "login,ddl,dml,admin"})
	if strings.Contains(other, group) {
		t.Errorf("%s emitted without permission", group)
	}
}
