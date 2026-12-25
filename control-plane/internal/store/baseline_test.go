package store

import (
	"context"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func openBaselineStore(t *testing.T) *Store {
	t.Helper()
	s, err := Open(filepath.Join(t.TempDir(), "baseline.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s
}

func TestBaselineSnapshotSeedDiffAndRemoval(t *testing.T) {
	ctx := context.Background()
	s := openBaselineStore(t)
	t0 := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	first := []BaselineItem{
		{Section: "server_config", Key: "xp_cmdshell", Value: `{"value":0,"is_advanced":true}`},
		{Section: "server_config", Key: "remote access", Value: `{"value":1,"is_advanced":true}`},
		{Section: "server_roles", Key: `["sysadmin","sa"]`, Value: `{"role":"sysadmin","member":"sa"}`},
	}
	n, err := s.ReplaceBaseline(ctx, "i1", first, t0)
	if err != nil || n != 0 {
		t.Fatalf("seed changes = %d, err %v, want 0", n, err)
	}
	if has, err := s.HasBaseline(ctx, "i1"); err != nil || !has {
		t.Fatalf("HasBaseline = %v, %v", has, err)
	}
	changes, err := s.BaselineChanges(ctx, "i1", time.Time{}, time.Time{})
	if err != nil || len(changes) != 0 {
		t.Fatalf("seed changes = %+v, %v, want none", changes, err)
	}
	items, err := s.BaselineItems(ctx, "i1", "", "")
	if err != nil || len(items) != 3 {
		t.Fatalf("items = %+v, %v", items, err)
	}

	second := []BaselineItem{
		{Section: "server_config", Key: "xp_cmdshell", Value: `{"value":1,"is_advanced":true}`},
		{Section: "server_config", Key: "remote access", Value: `{"value":1,"is_advanced":true}`},
		// sysadmin/sa removed, sysadmin/u added
		{Section: "server_roles", Key: `["sysadmin","u"]`, Value: `{"role":"sysadmin","member":"u"}`},
	}
	n, err = s.ReplaceBaseline(ctx, "i1", second, t0.Add(time.Hour))
	if err != nil || n != 3 {
		t.Fatalf("changes = %d, err %v, want 3", n, err)
	}
	items, _ = s.BaselineItems(ctx, "i1", "server_roles", "")
	if len(items) != 1 || items[0].Key != `["sysadmin","u"]` {
		t.Fatalf("stored roles = %+v", items)
	}
	changes, err = s.BaselineChanges(ctx, "i1", time.Time{}, time.Time{})
	if err != nil || len(changes) != 3 {
		t.Fatalf("changes = %+v, %v", changes, err)
	}
	byKey := map[string]BaselineChange{}
	for _, c := range changes {
		byKey[c.Section+"|"+c.Key] = c
	}
	changed := byKey[`server_config|xp_cmdshell`]
	if changed.Before == nil || changed.After == nil || *changed.Before != `{"value":0,"is_advanced":true}` || *changed.After != `{"value":1,"is_advanced":true}` {
		t.Errorf("changed = %+v", changed)
	}
	added := byKey[`server_roles|["sysadmin","u"]`]
	if added.Before != nil || added.After == nil {
		t.Errorf("added = %+v", added)
	}
	removed := byKey[`server_roles|["sysadmin","sa"]`]
	if removed.Before == nil || removed.After != nil {
		t.Errorf("removed = %+v", removed)
	}
	// Filtering by section and database.
	if got, _ := s.BaselineItems(ctx, "i1", "server_config", ""); len(got) != 2 {
		t.Errorf("filtered items = %+v", got)
	}
}

func TestBaselineRetentionAndEmptySnapshotMarker(t *testing.T) {
	ctx := context.Background()
	s := openBaselineStore(t)
	t0 := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	if _, err := s.ReplaceBaseline(ctx, "i1", []BaselineItem{{Section: "server_config", Key: "a", Value: `{"value":1}`}}, t0); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ReplaceBaseline(ctx, "i1", nil, t0.Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	if has, err := s.HasBaseline(ctx, "i1"); err != nil || !has {
		t.Fatalf("empty snapshot lost marker: %v %v", has, err)
	}
	with, err := s.InstancesWithBaseline(ctx)
	if err != nil || !with["i1"] {
		t.Fatalf("InstancesWithBaseline = %v, %v", with, err)
	}
	// Older than 90 days is pruned.
	if _, err := s.ReplaceBaseline(ctx, "i1", []BaselineItem{{Section: "server_config", Key: "a", Value: `{"value":2}`}}, t0.Add(100*24*time.Hour)); err != nil {
		t.Fatal(err)
	}
	changes, _ := s.BaselineChanges(ctx, "i1", time.Time{}, time.Time{})
	if len(changes) != 1 || changes[0].Before != nil || changes[0].After == nil || *changes[0].After != `{"value":2}` {
		t.Fatalf("after 100 days = %+v", changes)
	}

	// More than 5,000 changes keeps only the latest 5,000.
	s2 := openBaselineStore(t)
	if _, err := s2.ReplaceBaseline(ctx, "i1", []BaselineItem{{Section: "server_config", Key: "a", Value: `{"value":0}`}}, t0); err != nil {
		t.Fatal(err)
	}
	for i := 1; i <= 5001; i++ {
		ts := t0.Add(time.Duration(i) * time.Minute).Format(timeLayout)
		if _, err := s2.db.ExecContext(ctx, `INSERT INTO baseline_changes
			(instance_id, section, database_name, key, before, after, detected_at)
			VALUES ('i1', 'server_config', '', 'a', '{"value":0}', '{"value":1}', ?)`, ts); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s2.ReplaceBaseline(ctx, "i1", []BaselineItem{{Section: "server_config", Key: "a", Value: `{"value":0}`}}, t0.Add(6000*time.Minute)); err != nil {
		t.Fatal(err)
	}
	changes, _ = s2.BaselineChanges(ctx, "i1", time.Time{}, time.Time{})
	if len(changes) != 5000 {
		t.Fatalf("retained changes = %d, want 5000", len(changes))
	}
	if !changes[0].DetectedAt.After(changes[len(changes)-1].DetectedAt) {
		t.Fatalf("changes not newest first: first %v last %v", changes[0].DetectedAt, changes[len(changes)-1].DetectedAt)
	}
}

func TestBaselineRollbackHints(t *testing.T) {
	ptr := func(s string) *string { return &s }
	cfg := `{"value":0,"value_in_use":0,"is_dynamic":true,"is_advanced":false}`
	adv := `{"value":1,"value_in_use":1,"is_dynamic":true,"is_advanced":true}`
	perm := func(state string) string {
		return `{"grantee":"u","class":"SERVER","permission":"VIEW ANY DEFINITION","state":"` + state + `","grantor":null}`
	}
	dbPerm := func(class, state string) string {
		return `{"grantee":"u","class":"` + class + `","permission":"SELECT","state":"` + state + `","grantor":null}`
	}
	for _, tc := range []struct {
		name             string
		section, db, key string
		before, after    *string
		want             string
	}{
		{"server config", "server_config", "", "xp_cmdshell", ptr(cfg), ptr(adv), "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;"},
		{"server config advanced", "server_config", "", "Ad Hoc Distributed Queries", ptr(adv), ptr(cfg), "show advanced options"},
		{"database option", "databases", "", "TestDb", ptr(`{"trustworthy":true,"db_chaining":false,"auto_close":false,"read_only":false}`),
			ptr(`{"trustworthy":false,"db_chaining":false,"auto_close":false,"read_only":false}`), "ALTER DATABASE [TestDb] SET TRUSTWORTHY ON;"},
		{"database read only", "databases", "", "TestDb", ptr(`{"read_only":false}`), ptr(`{"read_only":true}`), "ALTER DATABASE [TestDb] SET READ_ONLY OFF;"},
		{"server role added", "server_roles", "", `["sysadmin","u"]`, nil, ptr(`{"role":"sysadmin","member":"u"}`), "ALTER SERVER ROLE [sysadmin] DROP MEMBER [u];"},
		{"server role removed", "server_roles", "", `["sysadmin","u"]`, ptr(`{"role":"sysadmin","member":"u"}`), nil, "ALTER SERVER ROLE [sysadmin] ADD MEMBER [u];"},
		{"db role removed", "db_roles", "TestDb", `["db_datareader","u"]`, ptr(`{"role":"db_datareader","member":"u"}`), nil, "USE [TestDb]; ALTER ROLE [db_datareader] ADD MEMBER [u];"},
		{"server grant", "server_permissions", "", `["u","SERVER","VIEW ANY DEFINITION",0,0]`, ptr(perm("GRANT")), ptr(perm("DENY")), "GRANT VIEW ANY DEFINITION TO [u];"},
		{"server deny", "server_permissions", "", `["u","SERVER","VIEW ANY DEFINITION",0,0]`, ptr(perm("DENY")), ptr(perm("GRANT")), "DENY VIEW ANY DEFINITION TO [u];"},
		{"server grant option", "server_permissions", "", `["u","SERVER","VIEW ANY DEFINITION",0,0]`, ptr(perm("GRANT_WITH_GRANT_OPTION")), ptr(perm("DENY")), "GRANT VIEW ANY DEFINITION TO [u] WITH GRANT OPTION;"},
		{"server revoke", "server_permissions", "", `["u","SERVER","VIEW ANY DEFINITION",0,0]`, ptr(perm("REVOKE")), ptr(perm("GRANT")), "REVOKE VIEW ANY DEFINITION FROM [u];"},
		{"db grant", "db_permissions", "TestDb", `["u","DATABASE","SELECT",0,0]`, ptr(dbPerm("DATABASE", "GRANT")), ptr(dbPerm("DATABASE", "DENY")), "USE [TestDb]; REVOKE SELECT FROM [u]; GRANT SELECT TO [u];"},
		{"added permission revoked", "db_permissions", "TestDb", `["u","DATABASE","SELECT",0,0]`, nil, ptr(dbPerm("DATABASE", "GRANT")), "USE [TestDb]; REVOKE SELECT FROM [u];"},
		{"object permission not guessed", "db_permissions", "TestDb", `["u","OBJECT","SELECT",5,0]`, ptr(dbPerm("OBJECT", "GRANT")), ptr(dbPerm("OBJECT", "DENY")), ""},
		{"unknown format", "server_config", "", "x", ptr(`not json`), ptr(cfg), ""},
		{"added server config has no before", "server_config", "", "x", nil, ptr(cfg), ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := BaselineRollback(tc.section, tc.db, tc.key, tc.before, tc.after)
			if tc.want == "" {
				if got != nil {
					t.Fatalf("rollback = %q, want nil", *got)
				}
				return
			}
			if got == nil || !strings.Contains(*got, tc.want) {
				t.Fatalf("rollback = %v, want containing %q", got, tc.want)
			}
		})
	}
}

func TestBaselineRollbackObjectLevelPermissions(t *testing.T) {
	ptr := func(s string) *string { return &s }
	objPerm := func(state string) string {
		return `{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"` + state + `","grantor":null,"schema":"dbo","object":"T"}`
	}
	colPerm := func(state string) string {
		return `{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"` + state + `","grantor":null,"schema":"dbo","object":"T","column":"C"}`
	}
	const key = `["u","OBJECT_OR_COLUMN","SELECT",5,1]`
	for _, tc := range []struct {
		name          string
		db            string
		before, after *string
		want          string
	}{
		{"object grant added", "TestDb", nil, ptr(objPerm("GRANT")), "REVOKE SELECT ON OBJECT::[dbo].[T] FROM [u];"},
		{"object deny added", "TestDb", nil, ptr(objPerm("DENY")), "REVOKE SELECT ON OBJECT::[dbo].[T] FROM [u];"},
		{"object grant removed", "TestDb", ptr(objPerm("GRANT")), nil, "GRANT SELECT ON OBJECT::[dbo].[T] TO [u];"},
		{"object deny removed", "TestDb", ptr(objPerm("DENY")), nil, "DENY SELECT ON OBJECT::[dbo].[T] TO [u];"},
		{"object grant to deny", "TestDb", ptr(objPerm("GRANT")), ptr(objPerm("DENY")), "REVOKE SELECT ON OBJECT::[dbo].[T] FROM [u]; GRANT SELECT ON OBJECT::[dbo].[T] TO [u];"},
		{"object deny to grant", "TestDb", ptr(objPerm("DENY")), ptr(objPerm("GRANT")), "REVOKE SELECT ON OBJECT::[dbo].[T] FROM [u]; DENY SELECT ON OBJECT::[dbo].[T] TO [u];"},
		{"object grant with grant option", "TestDb", ptr(objPerm("GRANT")), ptr(objPerm("GRANT_WITH_GRANT_OPTION")), "REVOKE SELECT ON OBJECT::[dbo].[T] FROM [u]; GRANT SELECT ON OBJECT::[dbo].[T] TO [u];"},
		{"column grant added", "TestDb", nil, ptr(colPerm("GRANT")), "REVOKE SELECT ON OBJECT::[dbo].[T] ([C]) FROM [u];"},
		{"column grant removed", "TestDb", ptr(colPerm("GRANT")), nil, "GRANT SELECT ON OBJECT::[dbo].[T] ([C]) TO [u];"},
		{"column state change", "TestDb", ptr(colPerm("GRANT")), ptr(colPerm("DENY")), "REVOKE SELECT ON OBJECT::[dbo].[T] ([C]) FROM [u]; GRANT SELECT ON OBJECT::[dbo].[T] ([C]) TO [u];"},
		{"missing schema", "TestDb", nil, ptr(`{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","object":"T"}`), ""},
		{"missing object", "TestDb", nil, ptr(`{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","schema":"dbo"}`), ""},
		{"empty schema", "TestDb", nil, ptr(`{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","schema":"","object":"T"}`), ""},
		{"invalid object control", "TestDb", nil, ptr(`{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","schema":"dbo","object":"T\n\nx"}`), ""},
		{"invalid column type", "TestDb", nil, ptr(`{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","schema":"dbo","object":"T","column":5}`), ""},
		{"same state with grantor change", "TestDb", ptr(`{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","grantor":"old","schema":"dbo","object":"T"}`), ptr(`{"grantee":"u","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","grantor":"new","schema":"dbo","object":"T"}`), ""},
		{"bracket escaping", "TestDb", nil, ptr(`{"grantee":"u]ser","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"GRANT","schema":"we]ird","object":"ta]ble","column":"c]ol"}`), "REVOKE SELECT ON OBJECT::[we]]ird].[ta]]ble] ([c]]ol]) FROM [u]]ser];"},
		{"unicode names", "TestDb", nil, ptr(`{"grantee":"usu_é","class":"OBJECT_OR_COLUMN","permission":"SELECT","state":"DENY","schema":"dbo","object":"Tabla_ñ","column":"Col_é"}`), "REVOKE SELECT ON OBJECT::[dbo].[Tabla_ñ] ([Col_é]) FROM [usu_é];"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := BaselineRollback("db_permissions", tc.db, key, tc.before, tc.after)
			if tc.want == "" {
				if got != nil {
					t.Fatalf("rollback = %q, want nil", *got)
				}
				return
			}
			if got == nil || *got != tc.want {
				t.Fatalf("rollback = %v, want %q", got, tc.want)
			}
		})
	}
}

func TestBaselineRollbackPermissionStateChangeAndAdvancedValue(t *testing.T) {
	ptr := func(s string) *string { return &s }
	serverPerm := func(state string) string {
		return `{"grantee":"u","class":"SERVER","permission":"VIEW ANY DEFINITION","state":"` + state + `","grantor":null}`
	}
	dbPerm := func(state string) string {
		return `{"grantee":"u","class":"DATABASE","permission":"SELECT","state":"` + state + `","grantor":null}`
	}
	for _, tc := range []struct {
		name          string
		section, db   string
		key           string
		before, after *string
		want          string
	}{
		{"server grant to deny", "server_permissions", "", `["u","SERVER","VIEW ANY DEFINITION",0,0]`,
			ptr(serverPerm("GRANT")), ptr(serverPerm("DENY")),
			"REVOKE VIEW ANY DEFINITION FROM [u]; GRANT VIEW ANY DEFINITION TO [u];"},
		{"server deny to grant", "server_permissions", "", `["u","SERVER","VIEW ANY DEFINITION",0,0]`,
			ptr(serverPerm("DENY")), ptr(serverPerm("GRANT")),
			"REVOKE VIEW ANY DEFINITION FROM [u]; DENY VIEW ANY DEFINITION TO [u];"},
		{"database grant to deny", "db_permissions", "TestDb", `["u","DATABASE","SELECT",0,0]`,
			ptr(dbPerm("GRANT")), ptr(dbPerm("DENY")),
			"USE [TestDb]; REVOKE SELECT FROM [u]; GRANT SELECT TO [u];"},
		{"database grant with grant option", "db_permissions", "TestDb", `["u","DATABASE","SELECT",0,0]`,
			ptr(dbPerm("GRANT")), ptr(dbPerm("GRANT_WITH_GRANT_OPTION")),
			"USE [TestDb]; REVOKE SELECT FROM [u]; GRANT SELECT TO [u];"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := BaselineRollback(tc.section, tc.db, tc.key, tc.before, tc.after)
			if got == nil || *got != tc.want {
				t.Fatalf("rollback = %v, want %q", got, tc.want)
			}
		})
	}
	// server_config needs is_advanced: absent means the rollback is unknown.
	if got := BaselineRollback("server_config", "", "xp_cmdshell", ptr(`{"value":0}`), ptr(`{"value":1}`)); got != nil {
		t.Fatalf("missing is_advanced rollback = %q, want nil", *got)
	}
	if got := BaselineRollback("server_config", "", "xp_cmdshell", ptr(`{"value":0,"is_advanced":false}`), ptr(`{"value":1,"is_advanced":false}`)); got == nil || *got != "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;" {
		t.Fatalf("known is_advanced rollback = %v", got)
	}
}

func TestBaselineChangeLine(t *testing.T) {
	before := `{"value":1,"is_advanced":false}`
	after := `{"value":0,"is_advanced":false}`
	line := BaselineChangeLine(BaselineChange{Section: "server_config", Key: "xp_cmdshell", Before: &before, After: &after})
	for _, want := range []string{"server_config", "xp_cmdshell", before, after, "→", "sp_configure"} {
		if !strings.Contains(line, want) {
			t.Errorf("line %q missing %q", line, want)
		}
	}
	noRB := BaselineChangeLine(BaselineChange{Section: "logins", DatabaseName: "master", Key: "sa", Before: &before, After: &after})
	if !strings.Contains(noRB, "sin rollback automático") {
		t.Errorf("line = %q", noRB)
	}
}
