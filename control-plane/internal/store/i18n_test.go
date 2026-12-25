package store

import (
	"context"
	"path/filepath"
	"testing"
	"time"
)

func TestStoreLineLanguageResolution(t *testing.T) {
	before, after := "0", "1"
	change := BaselineChange{Section: "logins", DatabaseName: "master", Key: "sa", Before: &before, After: &after}

	t.Run("unset env defaults to spanish", func(t *testing.T) {
		t.Setenv("SQLAUDIT_LANG", "")
		if got := BaselineChangeLine(change); got != `logins · master · sa: 0 → 1 (sin rollback automático)` {
			t.Fatalf("BaselineChangeLine = %q", got)
		}
		if got := ConfigChangeLine(BaselineChange{Section: "server_config", Key: "xp_cmdshell"}); got != "server_config · xp_cmdshell: antes desconocido → desconocido" {
			t.Fatalf("ConfigChangeLine = %q", got)
		}
	})

	t.Run("env en selects english", func(t *testing.T) {
		t.Setenv("SQLAUDIT_LANG", "en")
		if got := BaselineChangeLine(change); got != `logins · master · sa: 0 → 1 (no automatic rollback)` {
			t.Fatalf("BaselineChangeLine = %q", got)
		}
		if got := ConfigChangeLine(BaselineChange{Section: "server_config", Key: "configuration"}); got != "server configuration changed (RECONFIGURE)" {
			t.Fatalf("ConfigChangeLine = %q", got)
		}
	})

	t.Run("invalid env falls back to spanish", func(t *testing.T) {
		t.Setenv("SQLAUDIT_LANG", "fr")
		if got := BaselineChangeLine(change); got != `logins · master · sa: 0 → 1 (sin rollback automático)` {
			t.Fatalf("BaselineChangeLine = %q", got)
		}
	})

	t.Run("config incident changes resolves env", func(t *testing.T) {
		t.Setenv("SQLAUDIT_LANG", "en")
		ctx := context.Background()
		s, err := Open(filepath.Join(t.TempDir(), "config-env.db"))
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = s.Close() })
		now := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
		statement := "RECONFIGURE"
		if err := s.Insert(ctx, Event{
			ID: "cfg-env", OccurredAt: now.Add(-30 * time.Second), ReceivedAt: now,
			InstanceID: "i1", Engine: "sql_server", Category: "admin", Action: "ALTER_SETTINGS",
			Principal: "sa", Success: true, Severity: "info", SessionID: "s1", SequenceNo: 1,
			Raw: `{"session_id":"99"}`, Statement: &statement,
		}); err != nil {
			t.Fatal(err)
		}
		changes, err := s.ConfigIncidentChanges(ctx,
			AlarmRule{TemplateID: "config", WindowSeconds: 300},
			Incident{GroupKey: "{}", OpenedAt: now}, now)
		if err != nil {
			t.Fatal(err)
		}
		if len(changes) != 1 || changes[0].Key != "configuration" {
			t.Fatalf("changes = %+v", changes)
		}
	})
}
