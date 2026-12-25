package store

import (
	"context"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

func TestConfigChangeLineLocalized(t *testing.T) {
	t.Run("placeholder spanish", func(t *testing.T) {
		got := ConfigChangeLineLang(i18n.ES, BaselineChange{Section: "server_config", Key: "configuración"})
		if got != "configuración del servidor cambiada (RECONFIGURE)" {
			t.Fatalf("line = %q", got)
		}
	})
	t.Run("placeholder english", func(t *testing.T) {
		got := ConfigChangeLineLang(i18n.EN, BaselineChange{Section: "server_config", Key: "configuration"})
		want := "server configuration changed (RECONFIGURE)"
		if got != want {
			t.Fatalf("line = %q, want %q", got, want)
		}
		if strings.Contains(got, "configuración") {
			t.Errorf("english line still contains Spanish: %q", got)
		}
	})
	t.Run("unknown values spanish", func(t *testing.T) {
		got := ConfigChangeLineLang(i18n.ES, BaselineChange{Section: "server_config", Key: "xp_cmdshell"})
		want := "server_config · xp_cmdshell: antes desconocido → desconocido"
		if got != want {
			t.Fatalf("line = %q, want %q", got, want)
		}
	})
	t.Run("unknown values english", func(t *testing.T) {
		got := ConfigChangeLineLang(i18n.EN, BaselineChange{Section: "server_config", Key: "xp_cmdshell"})
		want := "server_config · xp_cmdshell: before unknown → unknown"
		if got != want {
			t.Fatalf("line = %q, want %q", got, want)
		}
		for _, spanish := range []string{"antes desconocido", "desconocido"} {
			if strings.Contains(got, spanish) {
				t.Errorf("english line still contains %q: %q", spanish, got)
			}
		}
	})
	t.Run("known values and rollback", func(t *testing.T) {
		before, after, rollback := "0", "1", "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;"
		c := BaselineChange{Section: "server_config", Key: "xp_cmdshell", Before: &before, After: &after, Rollback: &rollback}
		got := ConfigChangeLineLang(i18n.EN, c)
		want := `server_config · xp_cmdshell: 0 → 1 (EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;)`
		if got != want {
			t.Fatalf("line = %q, want %q", got, want)
		}
	})
}

func TestConfigIncidentChangesLocalizedPlaceholder(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "config-alert.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	now := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	statement := "RECONFIGURE"
	err = s.Insert(ctx, Event{
		ID: "cfg-r", OccurredAt: now.Add(-30 * time.Second), ReceivedAt: now,
		InstanceID: "i1", Engine: "sql_server", Category: "admin", Action: "ALTER_SETTINGS",
		Principal: "sa", Success: true, Severity: "info", SessionID: "s1", SequenceNo: 1,
		Raw: `{"session_id":"99"}`, Statement: &statement,
	})
	if err != nil {
		t.Fatal(err)
	}
	r := AlarmRule{TemplateID: "config", WindowSeconds: 300}
	inc := Incident{GroupKey: "{}", OpenedAt: now}

	t.Run("spanish", func(t *testing.T) {
		changes, err := s.ConfigIncidentChangesLang(ctx, i18n.ES, r, inc, now)
		if err != nil {
			t.Fatal(err)
		}
		if len(changes) != 1 || changes[0].Key != "configuración" {
			t.Fatalf("changes = %+v", changes)
		}
		if got := ConfigChangeLineLang(i18n.ES, changes[0]); got != "configuración del servidor cambiada (RECONFIGURE)" {
			t.Fatalf("line = %q", got)
		}
	})

	t.Run("english", func(t *testing.T) {
		changes, err := s.ConfigIncidentChangesLang(ctx, i18n.EN, r, inc, now)
		if err != nil {
			t.Fatal(err)
		}
		if len(changes) != 1 || changes[0].Key != "configuration" {
			t.Fatalf("changes = %+v", changes)
		}
		got := ConfigChangeLineLang(i18n.EN, changes[0])
		if got != "server configuration changed (RECONFIGURE)" {
			t.Fatalf("line = %q", got)
		}
		if strings.Contains(got, "configuración") {
			t.Errorf("english line still contains Spanish: %q", got)
		}
	})
}
