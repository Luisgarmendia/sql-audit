package factory

import (
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// maxAuditPredicateLen bounds the raw WHERE expression. The limit of SQL Server
// is the size of sys.server_audits.predicate (nvarchar(3000)), but it stores a
// normalized form (brackets, parentheses) that is longer than the text we
// send, so we keep a safety margin.
const maxAuditPredicateLen = 2500

// GenerateScriptWithExclusions is GenerateScript for callers that know the
// stored Noise exclusions (EffectiveExclusions of the instance). The
// server-audit script then builds its WHERE predicate from them and applies it
// to an existing audit with ALTER SERVER AUDIT. Rules that are disabled or
// belong to another instance are ignored.
func GenerateScriptWithExclusions(inst Instance, name string, params map[string]string, now time.Time, rules []store.ExclusionRule) (string, error) {
	return generateScript(inst, name, params, now, &rules)
}

// serverWhere is the audit WHERE predicate and what stayed agent-side.
type serverWhere struct {
	predicate string
	applied   []string // human-readable, for the script comments
	agentSide []string
}

// auditClause builds the NOT LIKE clause of one rule. ok is false with a
// reason when the rule has to stay agent-side.
//
// Supported audit predicate fields (Microsoft docs, "CREATE SERVER AUDIT"):
// server_principal_name, database_name, schema_name, object_name and
// application_name are filterable string fields; event_time, sequence_number,
// statement and additional_information are not. client_host (host_name) and
// action are deliberately left to the agent. Audit string literals have no
// documented N” form, so patterns with non-ASCII characters stay agent-side
// rather than risk a code-page conversion widening the filter.
func auditClause(r store.ExclusionRule) (clause, reason string, ok bool) {
	// One condition of several would hide more than the rule does.
	if len(r.Conditions) > 1 {
		return "", "combined rules are filtered by the agent", false
	}
	if !store.ServerSideExclusionField(r.Field) {
		return "", r.Field + " is filtered by the agent", false
	}
	for _, c := range r.Pattern {
		if c > 0x7e || isControl(c) {
			return "", "non-ASCII or control characters in the pattern", false
		}
	}
	like := func(col, glob string) string {
		return col + " NOT LIKE '" + lit(store.GlobToAuditLike(glob)) + "'"
	}
	// Server-side must never drop an event the agent would keep, so object
	// clauses keep events with an empty schema or object (the agent's canonical
	// name has no dot then, and logins and other object-less events have both
	// empty) and exclude only when every tested column is non-empty and matches.
	switch r.Field {
	case "principal":
		return like("server_principal_name", r.Pattern), "", true
	case "database":
		return like("database_name", r.Pattern), "", true
	case "application":
		return like("application_name", r.Pattern), "", true
	}
	// object: "schema.object" excludes only when both parts match; a bare
	// name matches object_name in any schema.
	i := strings.Index(r.Pattern, ".")
	if i < 0 {
		return "(object_name = '' OR " + like("object_name", r.Pattern) + ")", "", true
	}
	schema, object := r.Pattern[:i], r.Pattern[i+1:]
	if schema == "" || object == "" {
		return "", "malformed schema.object pattern", false
	}
	return "(schema_name = '' OR object_name = '' OR " + like("schema_name", schema) + " OR " + like("object_name", object) + ")", "", true
}

// exclusionLabel names a rule in the script comments.
func exclusionLabel(r store.ExclusionRule) string {
	conds := r.AllConditions()
	parts := make([]string, len(conds))
	for i, c := range conds {
		parts[i] = c.Field + " " + c.Pattern
	}
	return strings.Join(parts, " AND ")
}

// buildServerWhere merges the per-request exclude_principals (first, always
// applied) with the stored rules of inst.
func buildServerWhere(inst Instance, excludePrincipals string, rules []store.ExclusionRule) (serverWhere, error) {
	var w serverWhere
	seen := map[string]bool{}
	var clauses []string
	size := 0
	add := func(clause, label string) bool {
		if seen[clause] {
			return true
		}
		n := len(clause)
		if len(clauses) > 0 {
			n += len(" AND ")
		}
		if size+n > maxAuditPredicateLen {
			return false
		}
		seen[clause] = true
		clauses = append(clauses, clause)
		size += n
		w.applied = append(w.applied, label)
		return true
	}
	for _, p := range splitList(excludePrincipals) {
		if hasControl(p) || len(p) > maxIdentifierLen {
			return w, errors.New("exclude_principals contains control characters or an overlong pattern")
		}
		clause := "server_principal_name NOT LIKE '" + lit(store.GlobToAuditLike(p)) + "'"
		if !add(clause, "principal "+p+" (exclude_principals)") {
			return w, fmt.Errorf("exclude_principals exceeds the %d character limit of the audit predicate", maxAuditPredicateLen)
		}
	}
	for _, r := range rules {
		if !r.Enabled || (r.InstanceID != nil && *r.InstanceID != inst.ID) {
			continue
		}
		label := exclusionLabel(r)
		clause, reason, ok := auditClause(r)
		if ok && !add(clause, label) {
			ok, reason = false, "the predicate would exceed the "+fmt.Sprint(maxAuditPredicateLen)+" character limit"
		}
		if !ok {
			w.agentSide = append(w.agentSide, label+" ("+reason+")")
		}
	}
	w.predicate = strings.Join(clauses, " AND ")
	return w, nil
}

// writeWhereComments documents which exclusions went where.
func (g *scriptGen) writeWhereComments(w serverWhere) {
	g.w("-- Server-side (applied in the audit WHERE):\n")
	if len(w.applied) == 0 {
		g.w("--   (none)\n")
	}
	for _, a := range w.applied {
		g.w("--   " + commentText(a) + "\n")
	}
	if len(w.agentSide) > 0 {
		g.w("-- Agent-side (not applied in the audit WHERE):\n")
		for _, a := range w.agentSide {
			g.w("--   " + commentText(a) + "\n")
		}
	}
	g.w("-- Re-run this script after changing the Noise exclusions to refresh the WHERE.\n")
	g.w("-- Every re-run on an existing audit that applies a WHERE toggles the audit OFF and ON:\n")
	g.w("-- a short gap in collection each time. Re-run only when the exclusions changed.\n")
}

// alterWhere is the existing-audit branch: STATE OFF, ALTER ... WHERE (or
// REMOVE WHERE), STATE ON, restoring the state when the ALTER fails.
func (g *scriptGen) alterWhere(pred string) {
	audit, name := bracket(auditName), nlit(auditName)
	g.w("    DECLARE @was_enabled bit = (SELECT is_state_enabled FROM sys.server_audits WHERE name = " + name + ");\n")
	if pred == "" {
		g.w("    IF EXISTS (SELECT 1 FROM sys.server_audits WHERE name = " + name + " AND predicate IS NOT NULL)\n    BEGIN\n")
	} else {
		g.w("    BEGIN\n")
	}
	g.w("        BEGIN TRY\n")
	g.w("            IF @was_enabled = 1\n            ALTER SERVER AUDIT " + audit + " WITH (STATE = OFF);\n")
	if pred == "" {
		g.w("            ALTER SERVER AUDIT " + audit + " REMOVE WHERE;\n")
	} else {
		g.w("            ALTER SERVER AUDIT " + audit + "\n            WHERE " + pred + ";\n")
	}
	g.w("        END TRY\n        BEGIN CATCH\n")
	g.w("            IF @was_enabled = 1 AND EXISTS (SELECT 1 FROM sys.server_audits WHERE name = " + name + " AND is_state_enabled = 0)\n")
	g.w("                ALTER SERVER AUDIT " + audit + " WITH (STATE = ON);\n")
	g.w("            THROW;\n        END CATCH;\n")
	g.w("        IF @was_enabled = 1\n            ALTER SERVER AUDIT " + audit + " WITH (STATE = ON);\n")
	g.w("        PRINT N'Applied the audit WHERE predicate.';\n    END\n")
}
