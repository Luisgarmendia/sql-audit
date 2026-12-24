package factory

import (
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestServerAuditNeverAppliesExclusionsOrManagesWhere(t *testing.T) {
	out := gen(t, scriptInst(), "server-audit", map[string]string{
		"exclude_principals": `NT SERVICE\*, svc_?bk`,
	})
	code := stripComments(out)
	for _, leaked := range []string{
		"NT SERVICE",
		"svc_",
		"NOT LIKE",
		"server_principal_name",
		"ALTER SERVER AUDIT [SqlAuditPlatform] WHERE",
		"ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE",
		"@was_enabled",
	} {
		if strings.Contains(code, leaked) {
			t.Errorf("server-audit still writes or manages a predicate (%q):\n%s", leaked, out)
		}
	}
	if strings.Contains(out, "WHERE server_principal_name") {
		t.Errorf("an exclusion pattern reached the script:\n%s", out)
	}
	for _, want := range []string{
		"SELECT predicate FROM sys.server_audits WHERE name = N'SqlAuditPlatform'",
		"ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = OFF);",
		"ALTER SERVER AUDIT [SqlAuditPlatform] WHERE <su filtro>;",
		"ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE;",
		"ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = ON);",
		"If an earlier version wrote exclusion clauses into the audit filter",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing guidance %q\n%s", want, out)
		}
	}
}

func TestServerAuditPrintsCurrentPredicateWithoutChangingIt(t *testing.T) {
	out := gen(t, scriptInst(), "server-audit", nil)
	code := stripComments(out)
	for _, want := range []string{
		"DECLARE @current_predicate nvarchar(3000) = (SELECT predicate FROM sys.server_audits WHERE name = N'SqlAuditPlatform')",
		"PRINT N'Current audit WHERE predicate (left untouched by this script):'",
		"PRINT @current_predicate",
	} {
		if !strings.Contains(code, want) {
			t.Errorf("missing current-predicate guidance %q\n%s", want, out)
		}
	}
	for _, bad := range []string{"STATE = OFF", "REMOVE WHERE;", "WHERE server_principal_name"} {
		if strings.Contains(code, bad) {
			t.Errorf("server-audit changes or filters the predicate (%q):\n%s", bad, out)
		}
	}
}

func TestServerAuditCreateHasNoWhere(t *testing.T) {
	noPath := scriptInst()
	noPath.AuditPath = ""
	for _, inst := range []store.InstanceRecord{scriptInst(), noPath} {
		out := gen(t, inst, "server-audit", nil)
		code := stripComments(out)
		for _, create := range strings.Split(code, "CREATE SERVER AUDIT [SqlAuditPlatform]")[1:] {
			end := strings.Index(create, ";")
			if end < 0 {
				continue
			}
			if strings.Contains(create[:end], "WHERE ") {
				t.Errorf("CREATE SERVER AUDIT includes a WHERE predicate:\n%s", out)
			}
		}
	}
}

func TestAgentPermissionsGrantsViewServerState(t *testing.T) {
	sqlAuth := scriptInst()
	sqlAuth.SQLAuth = "sql"
	sqlAuth.SQLUsername = "audit_agent"
	for _, inst := range []store.InstanceRecord{scriptInst(), sqlAuth} {
		out := gen(t, inst, "agent-permissions", nil)
		for _, want := range []string{
			"N'VIEW SERVER STATE', N'CONTROL SERVER'", "p.state IN ('G', 'W')",
			"N'GRANT VIEW SERVER STATE TO ' + QUOTENAME(@login)", "VIEW SERVER SECURITY AUDIT",
		} {
			if !strings.Contains(out, want) {
				t.Errorf("missing %q\n%s", want, out)
			}
		}
	}
}
