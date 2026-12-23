package factory

import (
	"context"
	"strings"
	"testing"
)

// A POSIX audit path (SQL Server on Linux) is a valid instance audit_path.
func TestRegisterAcceptsPosixAuditPath(t *testing.T) {
	for _, path := range []string{
		"/var/opt/mssql/audit/*.sqlaudit",
		"/var/opt/mssql/audit/TEST.sqlaudit",
	} {
		t.Run(path, func(t *testing.T) {
			st := newFactoryStore(t)
			in := validInput()
			in.ID = "x"
			in.AuditPath = path
			if _, err := Register(context.Background(), st, testKey(t), in); err != nil {
				t.Fatalf("Register(%q): %v", path, err)
			}
		})
	}
	st := newFactoryStore(t)
	in := validInput()
	in.ID = "y"
	in.AuditPath = "/var/opt/mssql/audit"
	if _, err := Register(context.Background(), st, testKey(t), in); err == nil {
		t.Fatal("a bare POSIX folder must still be rejected")
	}
}

// Without an audit_path or audit_dir the script cannot know the host OS, so
// it picks the folder at run time.
func TestServerAuditDefaultFolderFollowsHostOSAtRuntime(t *testing.T) {
	inst := scriptInst()
	inst.AuditPath = ""
	out := gen(t, inst, "server-audit", nil)
	for _, want := range []string{
		"DECLARE @audit_dir nvarchar(260) = CASE WHEN @@VERSION LIKE N'%on Linux%' THEN N'/var/opt/mssql/audit/' ELSE N'D:\\SqlAudit\\' END;",
		"EXEC (N'CREATE SERVER AUDIT [SqlAuditPlatform]",
		"FILEPATH = N''' + @audit_dir + N'''",
		"<> @audit_dir",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q\n%s", want, out)
		}
	}
	if strings.Contains(out, "FILEPATH = N'D:") {
		t.Errorf("default must not hard-code a Windows folder:\n%s", out)
	}
}

func TestServerAuditPosixFoldersAreUsedLiterally(t *testing.T) {
	inst := scriptInst()
	inst.AuditPath = "/var/opt/mssql/audit/*.sqlaudit"
	out := gen(t, inst, "server-audit", nil)
	if !strings.Contains(out, "FILEPATH = N'/var/opt/mssql/audit/'") || strings.Contains(out, "@audit_dir") {
		t.Errorf("POSIX audit_path folder not used literally:\n%s", out)
	}
	inst.AuditPath = ""
	out = gen(t, inst, "server-audit", map[string]string{"audit_dir": "/data/audit"})
	if !strings.Contains(out, "FILEPATH = N'/data/audit/'") || strings.Contains(out, "@audit_dir") {
		t.Errorf("POSIX audit_dir not used literally:\n%s", out)
	}
}
