package health_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestDriftSchemaObjectPermissionGroup(t *testing.T) {
	const group = "SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP"
	const outdated = "El script de auditoría está desactualizado: los permisos sobre las tablas (GRANT, REVOKE y DENY) no se auditan hasta volver a aplicar el script server-spec"
	without := func(s *store.SpecState) {
		s.ServerSpecs[0].ActionGroups = slices.DeleteFunc(s.ServerSpecs[0].ActionGroups, func(g string) bool { return g == group })
	}
	// Start from a state that includes the group, simulating the current script.
	withGroup := func(cats string) store.SpecState {
		s := fullState(cats)
		if !slices.Contains(s.ServerSpecs[0].ActionGroups, group) {
			s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups, group)
		}
		return s
	}
	for _, tc := range []struct {
		name     string
		mutate   func(s *store.SpecState)
		status   string
		code     string
		messages []string
	}{
		{"never reported is informative", func(s *store.SpecState) { without(s) },
			health.StatusOK, health.CodeScriptOutdated, []string{outdated}},
		{"present is normal", func(*store.SpecState) {}, health.StatusOK, "", nil},
		{"remembered then removed is critical", func(s *store.SpecState) {
			s.ServerSpecs = append(s.ServerSpecs, store.ServerSpec{Name: store.RememberedGroupsSpec, ActionGroups: []string{group}})
			without(s)
		}, health.StatusCritical, health.CodeAuditDrift, []string{"Falta el grupo " + group + " en la especificación del servidor"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := withGroup("permission")
			tc.mutate(&s)
			r := evalDrift(&health.SpecInput{Categories: "permission", State: s})
			var got []string
			for _, reason := range r.Reasons {
				got = append(got, reason.Message)
				if tc.code != "" && reason.Code != tc.code {
					t.Errorf("code = %s, want %s", reason.Code, tc.code)
				}
			}
			if r.Status != tc.status || strings.Join(got, "|") != strings.Join(tc.messages, "|") {
				t.Fatalf("status = %s messages = %q, want %s %q", r.Status, got, tc.status, tc.messages)
			}
		})
	}
}
