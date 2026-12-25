package health_test

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/store"
)

// fullState is the configuration the platform expects for categories "login,admin".
func fullState(categories string) store.SpecState {
	req := factory.ExpectedServerGroups(categories, 0).Required
	return store.SpecState{
		ServerSpecs: []store.ServerSpec{{Name: "SqlAuditPlatform_Server", Enabled: true, ActionGroups: append([]string(nil), req...)}},
		DatabaseSpecs: []store.DatabaseSpec{{Database: "master", Name: "SqlAuditPlatform_DB", Enabled: true,
			Details: []store.SpecDetail{{ActionName: "EXECUTE", Class: "OBJECT", Schema: "sys", Object: "xp_cmdshell"}}}},
	}
}

func evalDrift(in *health.SpecInput) health.Result {
	now := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	return health.Evaluate([]store.AuditHealth{started()}, now, now, in)
}

func driftCodes(r health.Result) []string {
	var out []string
	for _, x := range r.Reasons {
		out = append(out, x.Code)
	}
	return out
}

func TestDrift(t *testing.T) {
	const cats = "login,admin"
	tests := []struct {
		name     string
		mutate   func(s *store.SpecState)
		major    int
		nilInput bool
		status   string
		code     string
		message  string
	}{
		{name: "everything present", status: health.StatusOK},
		{name: "no spec state (older agent)", nilInput: true, status: health.StatusOK},
		{name: "missing group", mutate: func(s *store.SpecState) {
			for i, g := range s.ServerSpecs[0].ActionGroups {
				if g == "SUCCESSFUL_LOGIN_GROUP" {
					s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups[:i], s.ServerSpecs[0].ActionGroups[i+1:]...)
					break
				}
			}
		}, status: health.StatusCritical, code: "audit_drift", message: "Falta el grupo SUCCESSFUL_LOGIN_GROUP en la especificación del servidor"},
		{name: "server spec disabled", mutate: func(s *store.SpecState) { s.ServerSpecs[0].Enabled = false },
			status: health.StatusCritical, code: "audit_drift", message: "La especificación SqlAuditPlatform_Server está deshabilitada"},
		{name: "server spec missing", mutate: func(s *store.SpecState) { s.ServerSpecs = nil },
			status: health.StatusCritical, code: "audit_drift", message: "Falta la especificación SqlAuditPlatform_Server"},
		{name: "xp_cmdshell spec missing", mutate: func(s *store.SpecState) { s.DatabaseSpecs = nil },
			status: health.StatusCritical, code: "audit_drift", message: "Falta la especificación de xp_cmdshell en master (especificaciones reportadas: ninguna)"},
		{name: "xp_cmdshell spec missing lists reported platform specs", mutate: func(s *store.SpecState) {
			s.DatabaseSpecs = []store.DatabaseSpec{{Database: "evodb", Name: "SqlAuditPlatform_DB", Enabled: true}}
		}, status: health.StatusCritical, code: "audit_drift", message: "Falta la especificación de xp_cmdshell en master (especificaciones reportadas: SqlAuditPlatform_DB en evodb)"},
		{name: "xp_cmdshell detail missing from master spec", mutate: func(s *store.SpecState) {
			s.DatabaseSpecs[0].Details = []store.SpecDetail{{ActionName: "SELECT", Class: "OBJECT", Schema: "dbo", Object: "orders"}}
		}, status: health.StatusCritical, code: "audit_drift", message: "La especificación de xp_cmdshell en master no reporta EXECUTE sobre sys.xp_cmdshell"},
		{name: "db spec disabled", mutate: func(s *store.SpecState) {
			s.DatabaseSpecs = append(s.DatabaseSpecs, store.DatabaseSpec{Database: "evodb", Name: "SqlAuditPlatform_DB", Enabled: false})
		}, status: health.StatusCritical, code: "audit_drift", message: "La especificación SqlAuditPlatform_DB está deshabilitada en evodb"},
		{name: "xp_cmdshell spec disabled is reported once as disabled", mutate: func(s *store.SpecState) { s.DatabaseSpecs[0].Enabled = false },
			status: health.StatusCritical, code: "audit_drift", message: "La especificación SqlAuditPlatform_DB está deshabilitada en master"},
		{name: "extra group", mutate: func(s *store.SpecState) {
			s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups, "DBCC_GROUP_X")
		}, status: health.StatusWarn, code: "audit_drift_extra", message: "Grupo adicional DBCC_GROUP_X en la especificación del servidor"},
		{name: "config error", mutate: func(s *store.SpecState) {
			c := int32(229)
			s.ConfigErrorCode = &c
			s.ServerSpecs = nil
		}, status: health.StatusWarn, code: "drift_unknown", message: "Sin permiso para verificar la configuración"},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			s := fullState(cats)
			if tc.mutate != nil {
				tc.mutate(&s)
			}
			in := &health.SpecInput{Categories: cats, ServerMajor: tc.major, State: s}
			if tc.nilInput {
				in = nil
			}
			r := evalDrift(in)
			if r.Status != tc.status {
				t.Fatalf("status = %s, want %s (%v)", r.Status, tc.status, r.Reasons)
			}
			if tc.code == "" {
				if len(r.Reasons) != 0 {
					t.Fatalf("reasons = %v, want none", r.Reasons)
				}
				return
			}
			if len(r.Reasons) != 1 || r.Reasons[0].Code != tc.code || r.Reasons[0].Message != tc.message {
				t.Fatalf("reasons = %+v, want one %s %q", r.Reasons, tc.code, tc.message)
			}
		})
	}
}

func TestDriftXPCmdshellMissingListsAtMostFiveSpecs(t *testing.T) {
	s := fullState("login,admin")
	s.DatabaseSpecs = nil
	for i := 0; i < 7; i++ {
		s.DatabaseSpecs = append(s.DatabaseSpecs, store.DatabaseSpec{Database: "db" + string(rune('0'+i)), Name: "SqlAuditPlatform_DB", Enabled: true})
	}
	r := evalDrift(&health.SpecInput{Categories: "login,admin", State: s})
	want := "Falta la especificación de xp_cmdshell en master (especificaciones reportadas: " + strings.Join([]string{
		"SqlAuditPlatform_DB en db0", "SqlAuditPlatform_DB en db1", "SqlAuditPlatform_DB en db2",
		"SqlAuditPlatform_DB en db3", "SqlAuditPlatform_DB en db4", "…",
	}, ", ") + ")"
	if len(r.Reasons) != 1 || r.Reasons[0].Message != want {
		t.Fatalf("reasons = %+v, want %q", r.Reasons, want)
	}
}

func TestDriftSensitivityGroupVersionGated(t *testing.T) {
	const cats = "ddl"
	const group = "SENSITIVITY_CLASSIFICATION_CHANGE_GROUP"
	for _, tc := range []struct {
		name    string
		major   int
		present bool
		want    []string
	}{
		{"unknown version, absent: not required", 0, false, nil},
		{"SQL Server 2017, absent: not required", 14, false, nil},
		{"SQL Server 2019, absent: required", 15, false, []string{"audit_drift"}},
		{"SQL Server 2019, present", 15, true, nil},
		{"unknown version, present: not extra", 0, true, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := fullState(cats)
			if tc.present {
				s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups, group)
			}
			r := evalDrift(&health.SpecInput{Categories: cats, ServerMajor: tc.major, State: s})
			got := driftCodes(r)
			if strings.Join(got, ",") != strings.Join(tc.want, ",") {
				t.Fatalf("codes = %v (%v), want %v", got, r.Reasons, tc.want)
			}
			if len(tc.want) == 1 && !strings.Contains(r.Reasons[0].Message, group) {
				t.Fatalf("message = %q", r.Reasons[0].Message)
			}
		})
	}
}

func TestDriftCriticalListedBeforeWarn(t *testing.T) {
	s := fullState("login")
	s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups[1:], "EXTRA_GROUP")
	r := evalDrift(&health.SpecInput{Categories: "login", State: s})
	if r.Status != health.StatusCritical || len(r.Reasons) != 2 || r.Reasons[0].Code != "audit_drift" || r.Reasons[1].Code != "audit_drift_extra" {
		t.Fatalf("result = %+v", r)
	}
}

func TestDriftTruncatedReportSuppressesMissingFindings(t *testing.T) {
	const cats = "login,admin"
	s := fullState(cats)
	s.Truncated = true
	s.ServerSpecs = nil
	s.DatabaseSpecs = []store.DatabaseSpec{{Database: "evodb", Name: "SqlAuditPlatform_DB", Enabled: true}}
	if r := evalDrift(&health.SpecInput{Categories: cats, State: s}); r.Status != health.StatusOK || len(r.Reasons) != 0 {
		t.Fatalf("truncated, nothing found: %+v, want ok without reasons", r)
	}

	// Missing group and missing xp_cmdshell spec are also not reported.
	s = fullState(cats)
	s.Truncated = true
	s.ServerSpecs[0].ActionGroups = s.ServerSpecs[0].ActionGroups[1:]
	s.DatabaseSpecs = nil
	if r := evalDrift(&health.SpecInput{Categories: cats, State: s}); len(r.Reasons) != 0 {
		t.Fatalf("truncated, missing group/xp spec: %+v, want none", r.Reasons)
	}

	// Disabled and extra findings stay.
	s = fullState(cats)
	s.Truncated = true
	s.ServerSpecs[0].Enabled = false
	s.ServerSpecs[0].ActionGroups = append(s.ServerSpecs[0].ActionGroups, "DBCC_GROUP_X")
	s.DatabaseSpecs = append(s.DatabaseSpecs, store.DatabaseSpec{Database: "evodb", Name: "SqlAuditPlatform_DB", Enabled: false})
	got := strings.Join(driftCodes(evalDrift(&health.SpecInput{Categories: cats, State: s})), ",")
	if got != "audit_drift,audit_drift,audit_drift_extra" {
		t.Fatalf("truncated, disabled/extra codes = %s", got)
	}
}

func TestDriftEmptyCatalogWithExistingAuditIsUnknown(t *testing.T) {
	r := evalDrift(&health.SpecInput{Categories: "login", State: store.SpecState{}})
	if r.Status != health.StatusWarn || len(r.Reasons) != 1 || r.Reasons[0].Code != "drift_unknown" ||
		r.Reasons[0].Message != "Sin permiso para verificar la configuración" {
		t.Fatalf("empty catalog = %+v", r)
	}
}

func TestNewSpecInputNilWhenInstanceUnknown(t *testing.T) {
	a := store.Agent{ID: "a1", InstanceID: "gone"}
	states := map[string]store.SpecState{"a1": {}}
	if in := health.NewSpecInput(states, map[string]string{"other": "login"}, a); in != nil {
		t.Fatalf("input = %+v, want nil (no drift evaluation)", in)
	}
	if in := health.NewSpecInput(states, map[string]string{"gone": ""}, a); in == nil {
		t.Fatal("instance with empty categories must still be evaluated")
	}
}

func TestDriftPasswordChangeGroup(t *testing.T) {
	const group = "LOGIN_CHANGE_PASSWORD_GROUP"
	const outdated = "El script de auditoría está desactualizado: los cambios de contraseña y los desbloqueos de cuentas no se auditan hasta volver a aplicar el script server-spec"
	missing := "Falta el grupo " + group + " en la especificación del servidor"
	// What ingest appends once the instance has reported the group.
	remembered := store.ServerSpec{Name: store.RememberedGroupsSpec, ActionGroups: []string{group}}
	without := func(s *store.SpecState, name string) {
		s.ServerSpecs[0].ActionGroups = slices.DeleteFunc(s.ServerSpecs[0].ActionGroups, func(g string) bool { return g == name })
	}

	for _, tc := range []struct {
		name     string
		cats     string
		mutate   func(s *store.SpecState)
		status   string
		messages []string
	}{
		{"configured before the group existed", "login,permission", func(s *store.SpecState) { without(s, group) },
			health.StatusOK, []string{outdated}},
		{"present, not yet remembered", "permission", func(*store.SpecState) {},
			health.StatusOK, nil},
		{"present and remembered", "permission", func(s *store.SpecState) {
			s.ServerSpecs = append(s.ServerSpecs, remembered)
		}, health.StatusOK, nil},
		{"seen, then removed", "permission", func(s *store.SpecState) {
			s.ServerSpecs = append(s.ServerSpecs, remembered)
			without(s, group)
		}, health.StatusCritical, []string{missing}},
		{"outdated, and another group removed", "permission", func(s *store.SpecState) {
			without(s, group)
			without(s, "SERVER_ROLE_MEMBER_CHANGE_GROUP")
		}, health.StatusCritical, []string{"Falta el grupo SERVER_ROLE_MEMBER_CHANGE_GROUP en la especificación del servidor", outdated}},
		{"category without the group", "login", func(*store.SpecState) {}, health.StatusOK, nil},
		{"truncated report proves nothing", "permission", func(s *store.SpecState) {
			without(s, group)
			s.Truncated = true
		}, health.StatusOK, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			s := fullState(tc.cats)
			tc.mutate(&s)
			r := evalDrift(&health.SpecInput{Categories: tc.cats, State: s})
			var got []string
			for _, reason := range r.Reasons {
				got = append(got, reason.Message)
				want := "audit_drift"
				if reason.Message == outdated {
					want = "audit_script_outdated"
				}
				if reason.Code != want {
					t.Errorf("code = %s, want %s", reason.Code, want)
				}
			}
			if r.Status != tc.status || !slices.Equal(got, tc.messages) {
				t.Fatalf("status = %s, messages = %q; want %s %q", r.Status, got, tc.status, tc.messages)
			}
		})
	}
}

func TestFollowedCoverageComesFromStoredEvents(t *testing.T) {
	followed := []store.FollowedTable{
		{InstanceID: "i1", DatabaseName: "db", SchemaName: "dbo", TableName: "orders",
			ObjectType: store.FollowedObjectTable, Status: store.FollowedStatusCovered},
		{InstanceID: "i1", DatabaseName: "db", SchemaName: "dbo", TableName: "sp_orders",
			ObjectType: store.FollowedObjectProcedure, Status: store.FollowedStatusPending},
		{InstanceID: "i2", DatabaseName: "db", SchemaName: "sales", TableName: "customers",
			ObjectType: store.FollowedObjectTable, Status: store.FollowedStatusCovered},
	}
	want := []health.TableCoverage{
		{Instance: "i1", Database: "db", Schema: "dbo", Table: "orders", CoveredBySpec: true},
		{Instance: "i1", Database: "db", Schema: "dbo", Table: "sp_orders", CoveredBySpec: false},
		{Instance: "i2", Database: "db", Schema: "sales", Table: "customers", CoveredBySpec: true},
	}
	if got := health.FollowedCoverage(followed); !slices.Equal(got, want) {
		t.Fatalf("FollowedCoverage = %+v, want %+v", got, want)
	}
}
