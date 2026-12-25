package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

func seedConfigPlaceholderIncident(t *testing.T, st *store.Store, now time.Time) store.Incident {
	t.Helper()
	ctx := context.Background()
	tpl, ok := rules.FindTemplate("config")
	if !ok {
		t.Fatal("config template missing")
	}
	r, err := tpl.Rule(rules.TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	insertConfigEvent(t, st, "cfg-r", "admin", "ALTER_SETTINGS", "", "RECONFIGURE", `{"session_id":"99"}`, 1, now.Add(-30*time.Second))
	if _, err := st.CreateRule(ctx, r, now); err != nil {
		t.Fatal(err)
	}
	if err := rules.NewEngine(st, nil).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	incs, err := st.ListIncidents(ctx, "")
	if err != nil || len(incs) != 1 {
		t.Fatalf("incidents = %+v, %v", incs, err)
	}
	return incs[0]
}

func configChangeKeys(t *testing.T, data []byte) []string {
	t.Helper()
	var doc struct {
		Changes []struct {
			Key string `json:"key"`
		} `json:"changes"`
	}
	if err := json.Unmarshal(data, &doc); err != nil {
		t.Fatalf("decode incident changes: %v", err)
	}
	keys := make([]string, 0, len(doc.Changes))
	for _, c := range doc.Changes {
		keys = append(keys, c.Key)
	}
	return keys
}

func TestConfigIncidentDetailUsesRequestLanguage(t *testing.T) {
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	for _, tc := range []struct {
		name, env, want string
		opts            []api.Option
	}{
		{"explicit english with default env", "", "configuration", []api.Option{api.WithLanguage(i18n.EN)}},
		{"env english without option", "en", "configuration", nil},
		{"default spanish", "", "configuración", nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("SQLAUDIT_LANG", tc.env)
			st := mustStore(t)
			opts := append([]api.Option{api.WithClock(func() time.Time { return now })}, tc.opts...)
			h := withToken(api.NewHandler(st, newDiscardLogger(), testAdminToken, opts...))
			inc := seedConfigPlaceholderIncident(t, st, now)
			w := alarmReq(h, "GET", "/api/incidents/"+inc.ID, "")
			if w.Code != http.StatusOK {
				t.Fatalf("detail = %d %s", w.Code, w.Body)
			}
			keys := configChangeKeys(t, w.Body.Bytes())
			if len(keys) != 1 || keys[0] != tc.want {
				t.Fatalf("change keys = %v, want [%s]", keys, tc.want)
			}
		})
	}
}

func TestEvidenceIncidentUsesRequestLanguage(t *testing.T) {
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	for _, tc := range []struct {
		name, env, want string
		opts            []api.Option
	}{
		{"explicit english with default env", "", "configuration", []api.Option{api.WithLanguage(i18n.EN)}},
		{"env english without option", "en", "configuration", nil},
		{"default spanish", "", "configuración", nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("SQLAUDIT_LANG", tc.env)
			opts := append([]api.Option{
				api.WithSMTPSettings(nil, archiveMasterKey),
				api.WithClock(func() time.Time { return now }),
			}, tc.opts...)
			h, st := newStorageEnv(t, t.TempDir(), opts...)
			inc := seedConfigPlaceholderIncident(t, st, now)
			w := evidenceRequest(t, h, "/api/evidence?incident_id="+inc.ID, viewerToken(t, st))
			if w.Code != http.StatusOK {
				t.Fatalf("evidence = %d %s", w.Code, w.Body)
			}
			pkg := readEvidenceZip(t, w.Body.Bytes())
			keys := configChangeKeys(t, pkg.entries["incident.json"])
			if len(keys) != 1 || keys[0] != tc.want {
				t.Fatalf("change keys = %v, want [%s]", keys, tc.want)
			}
		})
	}
}
