package api_test

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestAPILanguageEnglishAgentsHealth(t *testing.T) {
	h, st := newTestHandler(t, api.WithLanguage(i18n.EN))
	ctx := context.Background()
	if err := st.UpsertAgent(ctx, "never", "i-never", "1.0", time.Now().UTC()); err != nil {
		t.Fatal(err)
	}
	rec := get(t, h, "/api/agents")
	if rec.Code != 200 {
		t.Fatalf("GET /api/agents = %d %s", rec.Code, rec.Body)
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	health := agentByID(t, rows, "never")["health"].(map[string]any)
	reasons := health["reasons"].([]any)
	if len(reasons) != 1 || reasons[0].(map[string]any)["message"] != "no health data" {
		t.Fatalf("health = %#v", health)
	}
}

func TestAPILanguageEnvResolution(t *testing.T) {
	tests := []struct {
		name string
		env  string
		want string
	}{
		{"english env", "en", "no health data"},
		{"invalid env falls back to Spanish", "fr", "sin datos de salud"},
		{"absent env defaults Spanish", "", "sin datos de salud"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Setenv("SQLAUDIT_LANG", tt.env)
			h, st := newTestHandler(t)
			ctx := context.Background()
			if err := st.UpsertAgent(ctx, "never", "i-never", "1.0", time.Now().UTC()); err != nil {
				t.Fatal(err)
			}
			rows := decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
			health := agentByID(t, rows, "never")["health"].(map[string]any)
			reasons := health["reasons"].([]any)
			if len(reasons) != 1 || reasons[0].(map[string]any)["message"] != tt.want {
				t.Fatalf("SQLAUDIT_LANG=%q health = %#v, want %q", tt.env, health, tt.want)
			}
		})
	}
}

func TestAPILanguageBaselineGapEnglish(t *testing.T) {
	st := mustStore(t)
	ctx := context.Background()
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sql_server", Categories: "permission"}); err != nil {
		t.Fatal(err)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := withToken(api.NewHandler(st, log, testAdminToken, api.WithLanguage(i18n.EN)))
	tpl := listTemplates(t, h)["baseline"]
	if !strings.Contains(mustJSON(t, tpl), "no baseline") {
		t.Fatalf("baseline gap lacks 'no baseline': %s", mustJSON(t, tpl))
	}
	if strings.Contains(mustJSON(t, tpl), "sin línea base") {
		t.Fatalf("baseline gap still Spanish: %s", mustJSON(t, tpl))
	}
}

func TestAPILanguageSMTPTestEmailEnglish(t *testing.T) {
	st := mustStore(t)
	live := rules.NewSMTPSettings(rules.SMTPConfig{})
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := withToken(api.NewHandler(st, log, testAdminToken,
		api.WithSMTPSettings(live, smtpTestKey), api.WithLanguage(i18n.EN)))
	f := startFakeSMTP(t, false)
	if code, body := putSMTP(h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"alerts@x.com","tls":"none"}`, f.host, f.port)); code != 200 {
		t.Fatalf("PUT smtp = %d %s", code, body)
	}
	w := alarmReq(h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
	if w.Code != 200 {
		t.Fatalf("test email = %d %s", w.Code, w.Body)
	}
	f.wait(t)
	data, _ := f.snapshot()
	for _, want := range []string{
		"Subject: [SQL Audit] Test email",
		"This is a test email from SQL Audit. If you received it, the SMTP configuration is correct.",
	} {
		if !strings.Contains(data, want) {
			t.Errorf("email lacks %q: %s", want, data)
		}
	}
	if strings.Contains(data, "Correo de prueba") || strings.Contains(data, "Este es un correo") {
		t.Errorf("email still Spanish: %s", data)
	}
}
