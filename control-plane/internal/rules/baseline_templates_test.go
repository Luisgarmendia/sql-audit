package rules

import (
	"testing"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestNewHighRiskTemplatesMatchProbeEvents(t *testing.T) {
	for _, tc := range []struct {
		name   string
		id     string
		events []shape
		want   int
	}{
		{
			name:   "trustworthy on",
			id:     "trustworthy",
			events: []shape{{category: "ddl", action: "ALTER_DATABASE", principal: "sa", statement: "ALTER DATABASE db SET TRUSTWORTHY ON"}},
			want:   1,
		},
		{
			name: "batch text does not trigger trustworthy",
			id:   "trustworthy",
			events: []shape{{category: "ddl", action: "BATCH_COMPLETED", principal: "sa",
				statement: "ALTER DATABASE db SET TRUSTWORTHY ON"}},
			want: 0,
		},
		{
			name:   "plain alter database does not trigger trustworthy",
			id:     "trustworthy",
			events: []shape{{category: "ddl", action: "ALTER_DATABASE", principal: "sa", statement: "ALTER DATABASE db SET RECOVERY SIMPLE"}},
			want:   0,
		},
		{
			name:   "clr external access attempt",
			id:     "clr",
			events: []shape{{category: "admin", action: "EXTERNAL_ACCESS_ASSEMBLY", principal: "sa", failed: true, statement: "CREATE ASSEMBLY a FROM 'x' WITH PERMISSION_SET = EXTERNAL_ACCESS"}},
			want:   1,
		},
		{
			name:   "clr unsafe attempt",
			id:     "clr",
			events: []shape{{category: "admin", action: "UNSAFE_ASSEMBLY", principal: "sa", failed: true, statement: "CREATE ASSEMBLY a FROM 'x' WITH PERMISSION_SET = UNSAFE"}},
			want:   1,
		},
		{
			name:   "safe clr creation does not trigger clr",
			id:     "clr",
			events: []shape{{category: "ddl", action: "CREATE_OBJECT", principal: "sa", statement: "CREATE ASSEMBLY a FROM 'x' WITH PERMISSION_SET = SAFE"}},
			want:   0,
		},
		{
			name:   "ownership change",
			id:     "ownership",
			events: []shape{{category: "permission", action: "TAKE_OWNERSHIP", principal: "sa", object: "dbo.T", statement: "ALTER AUTHORIZATION ON OBJECT::dbo.T TO u"}},
			want:   1,
		},
		{
			name:   "companion impersonate does not trigger ownership",
			id:     "ownership",
			events: []shape{{category: "permission", action: "IMPERSONATE", principal: "sa", object: "dbo.T"}},
			want:   0,
		},
		{
			name:   "server role add",
			id:     "serverrole",
			events: []shape{{category: "permission", action: "ADD_MEMBER", principal: "sa", object: "sysadmin", statement: "ALTER SERVER ROLE sysadmin ADD MEMBER u"}},
			want:   1,
		},
		{
			name:   "server role drop",
			id:     "serverrole",
			events: []shape{{category: "permission", action: "DROP_MEMBER", principal: "sa", object: "sysadmin", statement: "ALTER SERVER ROLE sysadmin DROP MEMBER u"}},
			want:   1,
		},
		{
			name:   "database role add does not trigger serverrole",
			id:     "serverrole",
			events: []shape{{category: "permission", action: "ADD_MEMBER", principal: "sa", object: "db_datareader", statement: "ALTER ROLE db_datareader ADD MEMBER u"}},
			want:   0,
		},
		{
			name: "batch text does not trigger serverrole",
			id:   "serverrole",
			events: []shape{{category: "permission", action: "BATCH_COMPLETED", principal: "sa",
				statement: "ALTER SERVER ROLE sysadmin ADD MEMBER u"}},
			want: 0,
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := incidentsFor(t, tc.id, TemplateInputs{}, tc.events); got != tc.want {
				t.Errorf("incidents = %d, want %d", got, tc.want)
			}
		})
	}
}

func TestBaselineTemplateShape(t *testing.T) {
	tpl := templateByID(t, "baseline")
	if tpl.Name.ES != "Cambios de configuración y permisos del servidor" || tpl.Name.EN == "" {
		t.Errorf("name = %+v", tpl.Name)
	}
	if tpl.Severity != "critical" && tpl.Severity != "high" {
		t.Errorf("severity = %q", tpl.Severity)
	}
	if tpl.Filter != (store.AlarmFilter{}) {
		t.Errorf("filter = %+v, want empty", tpl.Filter)
	}
	if len(tpl.Categories) != 0 {
		t.Errorf("categories = %v, want none", tpl.Categories)
	}
	if len(tpl.GroupBy) != 1 || tpl.GroupBy[0] != "instance_id" {
		t.Errorf("group_by = %v, want [instance_id]", tpl.GroupBy)
	}
	if inputs := tpl.Inputs(); len(inputs) != 0 {
		t.Errorf("inputs = %+v, want none", inputs)
	}
}
