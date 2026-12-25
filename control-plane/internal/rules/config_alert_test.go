package rules

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func configEvent(t *testing.T, f *fixture, id, category, action, object, principal, statement, raw string, at time.Time) {
	t.Helper()
	f.seq++
	obj := object
	var objPtr, stmtPtr *string
	if obj != "" {
		objPtr = &obj
	}
	if statement != "" {
		stmtPtr = &statement
	}
	if err := f.s.Insert(context.Background(), store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
		Category: category, Action: action, Principal: principal, ObjectName: objPtr,
		Success: true, Severity: "info", SessionID: "sess-fallback", SequenceNo: f.seq,
		Raw: raw, Statement: stmtPtr,
	}); err != nil {
		t.Fatal(err)
	}
}

func activateConfigRule(t *testing.T, f *fixture) store.AlarmRule {
	t.Helper()
	r, err := templateByID(t, "config").Rule(TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	created, err := f.s.CreateRule(context.Background(), r, now)
	if err != nil {
		t.Fatal(err)
	}
	return created
}

func TestConfigAlertNotificationLinesWithBaseline(t *testing.T) {
	f := newFixture(t)
	r := activateConfigRule(t, f)
	baselineSnapshot(f.s, "i1", now.Add(-2*time.Hour), `{"value":0,"is_advanced":false}`)
	configEvent(t, f, "cfg1", "admin", "ALTER_SETTINGS", "", "sa",
		"EXEC sp_configure 'xp_cmdshell', 1; RECONFIGURE", `{"session_id":"52"}`, now.Add(-30*time.Second))
	rec := &recorder{}
	f.tick(rec, now)
	incs := f.incidents(r)
	if len(incs) != 1 || rec.count() != 1 {
		t.Fatalf("incidents = %+v notifications = %d", incs, rec.count())
	}
	if len(rec.ns[0].Lines) == 0 {
		t.Fatal("config notification has no lines")
	}
	line := strings.Join(rec.ns[0].Lines, "\n")
	for _, want := range []string{"xp_cmdshell", "0", "1", "→", "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;"} {
		if !strings.Contains(line, want) {
			t.Errorf("lines %q missing %q", line, want)
		}
	}
}

func TestConfigAlertCompanionSpConfigureEvent(t *testing.T) {
	f := newFixture(t)
	r := activateConfigRule(t, f)
	baselineSnapshot(f.s, "i1", now.Add(-2*time.Hour), `{"value":0,"is_advanced":false}`)
	configEvent(t, f, "cfg-c", "dml", "EXECUTE", "sys.sp_configure", "sa",
		"EXEC sp_configure N'xp_cmdshell', 1", `{"session_id":"77"}`, now.Add(-31*time.Second))
	configEvent(t, f, "cfg-p", "admin", "ALTER_SETTINGS", "", "sa",
		"RECONFIGURE", `{"session_id":"77"}`, now.Add(-30*time.Second))
	rec := &recorder{}
	f.tick(rec, now)
	if incs := f.incidents(r); len(incs) != 1 || rec.count() != 1 {
		t.Fatalf("incidents = %+v notifications = %d", incs, rec.count())
	}
	line := strings.Join(rec.ns[0].Lines, "\n")
	for _, want := range []string{"xp_cmdshell", "0", "1", "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;"} {
		if !strings.Contains(line, want) {
			t.Errorf("companion lines %q missing %q", line, want)
		}
	}
}

func TestConfigAlertWithoutOptionOrBaselineDoesNotInventValues(t *testing.T) {
	t.Run("no option fallback line", func(t *testing.T) {
		f := newFixture(t)
		r := activateConfigRule(t, f)
		baselineSnapshot(f.s, "i1", now.Add(-2*time.Hour), `{"value":0,"is_advanced":false}`)
		configEvent(t, f, "cfg-r", "admin", "ALTER_SETTINGS", "", "sa",
			"RECONFIGURE", `{"session_id":"99"}`, now.Add(-30*time.Second))
		rec := &recorder{}
		f.tick(rec, now)
		if incs := f.incidents(r); len(incs) != 1 || rec.count() != 1 {
			t.Fatalf("incidents = %+v notifications = %d", incs, rec.count())
		}
		line := strings.Join(rec.ns[0].Lines, "\n")
		if !strings.Contains(line, "configuración del servidor cambiada (RECONFIGURE)") {
			t.Fatalf("fallback line = %q", line)
		}
	})
	t.Run("no baseline before unknown", func(t *testing.T) {
		f := newFixture(t)
		r := activateConfigRule(t, f)
		configEvent(t, f, "cfg-n", "admin", "ALTER_SETTINGS", "", "sa",
			"EXEC sp_configure 'xp_cmdshell', 1; RECONFIGURE", `{"session_id":"88"}`, now.Add(-30*time.Second))
		rec := &recorder{}
		f.tick(rec, now)
		if incs := f.incidents(r); len(incs) != 1 || rec.count() != 1 {
			t.Fatalf("incidents = %+v notifications = %d", incs, rec.count())
		}
		line := strings.Join(rec.ns[0].Lines, "\n")
		if !strings.Contains(line, "xp_cmdshell") || !strings.Contains(line, "antes desconocido") || !strings.Contains(line, "1") {
			t.Fatalf("no-baseline line = %q", line)
		}
		if strings.Contains(line, "sp_configure N'xp_cmdshell', ") {
			t.Fatalf("no-baseline invented rollback: %q", line)
		}
	})
}

func TestConfigAlertAdvancedOptionRollback(t *testing.T) {
	f := newFixture(t)
	r := activateConfigRule(t, f)
	baselineSnapshot(f.s, "i1", now.Add(-2*time.Hour), `{"value":0,"is_advanced":true}`)
	configEvent(t, f, "cfg-a", "admin", "ALTER_SETTINGS", "", "sa",
		"EXEC sp_configure 'xp_cmdshell', 1; RECONFIGURE", `{"session_id":"42"}`, now.Add(-30*time.Second))
	rec := &recorder{}
	f.tick(rec, now)
	if incs := f.incidents(r); len(incs) != 1 || rec.count() != 1 {
		t.Fatalf("incidents = %+v notifications = %d", incs, rec.count())
	}
	line := strings.Join(rec.ns[0].Lines, "\n")
	if !strings.Contains(line, "show advanced options") || !strings.Contains(line, "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;") {
		t.Fatalf("advanced lines = %q", line)
	}
}
