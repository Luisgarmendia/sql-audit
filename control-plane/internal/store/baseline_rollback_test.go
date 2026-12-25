package store

import (
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

func TestBaselineChangeLineLocalized(t *testing.T) {
	before, after := `{"value":1}`, `{"value":0}`
	change := BaselineChange{Section: "logins", Key: "sa", Before: &before, After: &after}
	t.Run("spanish", func(t *testing.T) {
		got := BaselineChangeLineLang(i18n.ES, change)
		want := `logins · servidor · sa: {"value":1} → {"value":0} (sin rollback automático)`
		if got != want {
			t.Fatalf("line = %q, want %q", got, want)
		}
	})
	t.Run("english", func(t *testing.T) {
		got := BaselineChangeLineLang(i18n.EN, change)
		want := `logins · server · sa: {"value":1} → {"value":0} (no automatic rollback)`
		if got != want {
			t.Fatalf("line = %q, want %q", got, want)
		}
		for _, spanish := range []string{"servidor", "sin rollback automático"} {
			if strings.Contains(got, spanish) {
				t.Errorf("english line still contains %q: %q", spanish, got)
			}
		}
	})
	t.Run("database name kept", func(t *testing.T) {
		c := change
		c.DatabaseName = "master"
		got := BaselineChangeLineLang(i18n.EN, c)
		if !strings.Contains(got, "logins · master · sa:") {
			t.Fatalf("line = %q", got)
		}
	})
}
