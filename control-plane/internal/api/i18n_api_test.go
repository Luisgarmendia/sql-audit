package api_test

import (
	"context"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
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

func getWithAcceptLanguage(t *testing.T, h http.Handler, target, header string) *httptest.ResponseRecorder {
	t.Helper()
	req := httptest.NewRequest(http.MethodGet, target, nil)
	req.Host = "127.0.0.1:8080"
	if header != "" {
		req.Header.Set("Accept-Language", header)
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func agentHealthMessage(t *testing.T, h http.Handler, header string) string {
	t.Helper()
	rec := getWithAcceptLanguage(t, h, "/api/agents", header)
	if rec.Code != 200 {
		t.Fatalf("GET /api/agents = %d %s", rec.Code, rec.Body)
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	health := agentByID(t, rows, "never")["health"].(map[string]any)
	reasons := health["reasons"].([]any)
	if len(reasons) != 1 {
		t.Fatalf("health reasons = %#v", reasons)
	}
	message, _ := reasons[0].(map[string]any)["message"].(string)
	return message
}

func TestAPILanguageAcceptLanguageHeader(t *testing.T) {
	tests := []struct {
		name   string
		env    string
		header string
		want   string
	}{
		{"english header", "", "en", "no health data"},
		{"english region header", "", "en-US", "no health data"},
		{"spanish header", "", "es", "sin datos de salud"},
		{"spanish region header", "", "es-MX", "sin datos de salud"},
		{"header overrides english env", "en", "es", "sin datos de salud"},
		{"header overrides spanish env", "es", "en", "no health data"},
		{"other header falls back to env", "en", "fr", "no health data"},
		{"absent header uses env", "en", "", "no health data"},
		{"absent header and env defaults Spanish", "", "", "sin datos de salud"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Setenv("SQLAUDIT_LANG", tt.env)
			h, st := newTestHandler(t)
			ctx := context.Background()
			if err := st.UpsertAgent(ctx, "never", "i-never", "1.0", time.Now().UTC()); err != nil {
				t.Fatal(err)
			}
			if got := agentHealthMessage(t, h, tt.header); got != tt.want {
				t.Fatalf("SQLAUDIT_LANG=%q Accept-Language=%q message = %q, want %q", tt.env, tt.header, got, tt.want)
			}
		})
	}
}

func TestAPILanguageOptionOverridesAcceptLanguageHeader(t *testing.T) {
	tests := []struct {
		name   string
		lang   i18n.Lang
		header string
		want   string
	}{
		{"explicit Spanish beats English header", i18n.ES, "en", "sin datos de salud"},
		{"explicit English beats Spanish header", i18n.EN, "es", "no health data"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Setenv("SQLAUDIT_LANG", "")
			h, st := newTestHandler(t, api.WithLanguage(tt.lang))
			ctx := context.Background()
			if err := st.UpsertAgent(ctx, "never", "i-never", "1.0", time.Now().UTC()); err != nil {
				t.Fatal(err)
			}
			if got := agentHealthMessage(t, h, tt.header); got != tt.want {
				t.Fatalf("WithLanguage(%q) Accept-Language=%q message = %q, want %q", tt.lang, tt.header, got, tt.want)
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
