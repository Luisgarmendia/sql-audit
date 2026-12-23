package health

import (
	"fmt"
	"slices"
	"strings"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

// Reason codes of configuration drift.
const (
	CodeAuditDrift      = "audit_drift"
	CodeAuditDriftExtra = "audit_drift_extra"
	CodeDriftUnknown    = "drift_unknown"
	// CodeScriptOutdated is informative: it does not raise the status.
	CodeScriptOutdated = "audit_script_outdated"
)

// SpecInput is what drift is computed from: the audit specifications an agent
// reported and what the control plane expects for its instance. A nil
// *SpecInput (older agent, nothing reported yet) means "no data": no drift reason.
type SpecInput struct {
	// Categories is the instance's stored categories CSV (empty means all).
	Categories string
	// ServerMajor is the SQL Server major version, 0 when unknown (the
	// version-gated sensitivity group is then not required).
	ServerMajor int
	State       store.SpecState
}

// NewSpecInput returns the drift input of an agent, or nil when it never sent
// spec state or its instance is unknown (its expected groups cannot be computed,
// and an unknown instance must not be read as "all categories").
func NewSpecInput(states map[string]store.SpecState, categories map[string]string, a store.Agent) *SpecInput {
	st, ok := states[a.ID]
	if !ok {
		return nil
	}
	cats, ok := categories[a.InstanceID]
	if !ok {
		return nil
	}
	return &SpecInput{Categories: cats, State: st}
}

type finding struct {
	status string
	reason Reason
}

func isPlatformSpec(name string) bool {
	return len(name) >= len(factory.PlatformSpecPrefix) && strings.EqualFold(name[:len(factory.PlatformSpecPrefix)], factory.PlatformSpecPrefix)
}

func isXPCmdshellDetail(d store.SpecDetail) bool {
	return strings.EqualFold(d.Class, "OBJECT") && strings.EqualFold(d.Schema, "sys") && strings.EqualFold(d.Object, "xp_cmdshell")
}

// seenBefore reports whether the control plane remembers this instance having
// reported group (see store.RememberedGroupsSpec).
func seenBefore(specs []store.ServerSpec, group string) bool {
	return slices.ContainsFunc(specs, func(s store.ServerSpec) bool {
		return s.Name == store.RememberedGroupsSpec && slices.Contains(s.ActionGroups, group)
	})
}

// reportedPlatformSpecs names the platform database specifications an agent did
// report, at most five, for the missing-xp_cmdshell diagnostic.
func reportedPlatformSpecs(specs []store.DatabaseSpec) string {
	var names []string
	for _, d := range specs {
		if isPlatformSpec(d.Name) {
			names = append(names, fmt.Sprintf("%s en %s", d.Name, d.Database))
		}
	}
	if len(names) == 0 {
		return "ninguna"
	}
	more := len(names) > 5
	if more {
		names = names[:5]
	}
	out := strings.Join(names, ", ")
	if more {
		out += ", …"
	}
	return out
}

// driftFindings compares the reported configuration with the expected one.
// Missing or disabled parts are critical, extra server groups are warnings; a
// catalog the agent could not read yields only drift_unknown (the specs are
// then partial, so nothing is compared); so does an empty report while the audit
// exists (audited: no visibility permission returns zero rows). A truncated
// report proves no absence, so "missing" findings are skipped; disabled and
// extra ones stay. The password change group is missing from every installation
// scripted before it existed: never seen it is an outdated script
// (informative), seen before it was removed (critical).
func driftFindings(in SpecInput, audited bool) []finding {
	st := in.State
	unreadable := st.ConfigErrorCode != nil || (st.ConfigErrorMessage != nil && *st.ConfigErrorMessage != "")
	if unreadable || (audited && len(st.ServerSpecs) == 0 && len(st.DatabaseSpecs) == 0) {
		return []finding{{StatusWarn, Reason{Code: CodeDriftUnknown, Message: "Sin permiso para verificar la configuración"}}}
	}
	var out []finding
	crit := func(msg string) {
		out = append(out, finding{StatusCritical, Reason{Code: CodeAuditDrift, Message: msg}})
	}
	var server *store.ServerSpec
	for i := range st.ServerSpecs {
		if strings.EqualFold(st.ServerSpecs[i].Name, factory.ServerSpecName) {
			server = &st.ServerSpecs[i]
			break
		}
	}
	if server == nil {
		if !st.Truncated {
			crit(fmt.Sprintf("Falta la especificación %s", factory.ServerSpecName))
		}
	} else {
		if !server.Enabled {
			crit(fmt.Sprintf("La especificación %s está deshabilitada", factory.ServerSpecName))
		}
		want := factory.ExpectedServerGroups(in.Categories, in.ServerMajor)
		for _, g := range want.Required {
			if st.Truncated || slices.ContainsFunc(server.ActionGroups, func(a string) bool { return strings.EqualFold(a, g) }) {
				continue
			}
			if g == factory.PasswordChangeGroup && !seenBefore(st.ServerSpecs, g) {
				out = append(out, finding{StatusOK, Reason{Code: CodeScriptOutdated,
					Message: "El script de auditoría está desactualizado: los cambios de contraseña y los desbloqueos de cuentas no se auditan hasta volver a aplicar el script server-spec"}})
				continue
			}
			crit(fmt.Sprintf("Falta el grupo %s en la especificación del servidor", g))
		}
		extra := slices.Clone(server.ActionGroups)
		slices.Sort(extra)
		for _, g := range slices.Compact(extra) {
			if !slices.ContainsFunc(want.Allowed, func(a string) bool { return strings.EqualFold(a, g) }) {
				out = append(out, finding{StatusWarn, Reason{Code: CodeAuditDriftExtra,
					Message: fmt.Sprintf("Grupo adicional %s en la especificación del servidor", g)}})
			}
		}
	}
	masterSpec, xp := false, false
	for _, d := range st.DatabaseSpecs {
		if !isPlatformSpec(d.Name) {
			continue
		}
		if strings.EqualFold(d.Database, "master") {
			masterSpec = true
			if slices.ContainsFunc(d.Details, isXPCmdshellDetail) {
				xp = true
			}
		}
		if !d.Enabled {
			crit(fmt.Sprintf("La especificación %s está deshabilitada en %s", d.Name, d.Database))
		}
	}
	if !xp && !st.Truncated {
		if masterSpec {
			crit("La especificación de xp_cmdshell en master no reporta EXECUTE sobre sys.xp_cmdshell")
		} else {
			crit(fmt.Sprintf("Falta la especificación de xp_cmdshell en master (especificaciones reportadas: %s)", reportedPlatformSpecs(st.DatabaseSpecs)))
		}
	}
	return out
}

// TableCoverage tells whether a platform database audit specification covers a
// followed table.
type TableCoverage struct {
	Instance, Database, Schema, Table string
	CoveredBySpec                     bool
}

// FollowedCoverage reports, for each followed table, whether an enabled
// platform database specification of its database audits the table (OBJECT
// detail on schema and table) or its whole schema (SCHEMA detail). The order of
// followed is kept.
func FollowedCoverage(st store.SpecState, followed []store.FollowedTable) []TableCoverage {
	out := make([]TableCoverage, 0, len(followed))
	for _, f := range followed {
		c := TableCoverage{Instance: f.InstanceID, Database: f.DatabaseName, Schema: f.SchemaName, Table: f.TableName}
		for _, d := range st.DatabaseSpecs {
			if !d.Enabled || !isPlatformSpec(d.Name) || !strings.EqualFold(d.Database, f.DatabaseName) {
				continue
			}
			if slices.ContainsFunc(d.Details, func(x store.SpecDetail) bool {
				if !strings.EqualFold(x.Schema, f.SchemaName) {
					return false
				}
				return strings.EqualFold(x.Class, "SCHEMA") || (strings.EqualFold(x.Class, "OBJECT") && strings.EqualFold(x.Object, f.TableName))
			}) {
				c.CoveredBySpec = true
				break
			}
		}
		out = append(out, c)
	}
	return out
}
