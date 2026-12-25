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
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

func requestWithLanguage(h http.Handler, method, target, body, token, lang string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "127.0.0.1:8080"
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	if lang != "" {
		r.Header.Set("Accept-Language", lang)
	}
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func TestReportExportAcceptLanguageEnglish(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	h, st := newTestHandler(t)
	seedStore(t, st)
	w := requestWithLanguage(h, http.MethodGet,
		"/api/reports/export?kind=principal&format=csv&principal=alice&from=2026-02-01T09:00:00Z&to=2026-02-01T09:10:00Z",
		"", testAdminToken, "en")
	if w.Code != http.StatusOK {
		t.Fatalf("export = %d %s", w.Code, w.Body)
	}
	body := w.Body.String()
	for _, want := range []string{"# Report", "Field,Value", "# Summary", "Metric,Value", "Total events"} {
		if !strings.Contains(body, want) {
			t.Errorf("CSV export lacks %q: %s", want, body)
		}
	}
	for _, unwanted := range []string{"# Informe", "Total de eventos"} {
		if strings.Contains(body, unwanted) {
			t.Errorf("CSV export kept Spanish %q: %s", unwanted, body)
		}
	}
}

func TestSMTPTestEmailAcceptLanguageEnglish(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	st := mustStore(t)
	live := rules.NewSMTPSettings(rules.SMTPConfig{})
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := withToken(api.NewHandler(st, log, testAdminToken, api.WithSMTPSettings(live, smtpTestKey)))
	f := startFakeSMTP(t, false)
	if code, body := putSMTP(h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"alerts@x.com","tls":"none"}`, f.host, f.port)); code != 200 {
		t.Fatalf("PUT smtp = %d %s", code, body)
	}
	w := requestWithLanguage(h, http.MethodPost, "/api/settings/smtp/test", `{"to":"ops@x.com"}`, testAdminToken, "en")
	if w.Code != http.StatusOK {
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

func TestAlarmTemplateActivationDefaultNameAcceptLanguageEnglish(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	st := mustStore(t)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := withToken(api.NewHandler(st, log, testAdminToken))
	w := requestWithLanguage(h, http.MethodPost, "/api/alarm-templates/drop/activate", `{}`, testAdminToken, "en")
	if w.Code != http.StatusCreated {
		t.Fatalf("activate = %d %s", w.Code, w.Body)
	}
	rule := decode[struct {
		Name string `json:"name"`
	}](t, w)
	if want := "Table or database dropped"; rule.Name != want {
		t.Fatalf("rule name = %q, want English default %q", rule.Name, want)
	}
}

func TestAlarmTemplateListBaselineGapAcceptLanguageEnglish(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	st := mustStore(t)
	ctx := context.Background()
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sql_server", Categories: "permission"}); err != nil {
		t.Fatal(err)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := withToken(api.NewHandler(st, log, testAdminToken))
	w := requestWithLanguage(h, http.MethodGet, "/api/alarm-templates", "", testAdminToken, "en")
	if w.Code != http.StatusOK {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	body := w.Body.String()
	if !strings.Contains(body, "no baseline") {
		t.Errorf("template list lacks 'no baseline': %s", body)
	}
	if strings.Contains(body, "sin línea base") {
		t.Errorf("template list still Spanish: %s", body)
	}
}

func TestConfigIncidentDetailAcceptLanguageEnglish(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	st := mustStore(t)
	h := withToken(api.NewHandler(st, newDiscardLogger(), testAdminToken, api.WithClock(func() time.Time { return now })))
	inc := seedConfigPlaceholderIncident(t, st, now)
	w := requestWithLanguage(h, http.MethodGet, "/api/incidents/"+inc.ID, "", testAdminToken, "en")
	if w.Code != http.StatusOK {
		t.Fatalf("detail = %d %s", w.Code, w.Body)
	}
	keys := configChangeKeys(t, w.Body.Bytes())
	if len(keys) != 1 || keys[0] != "configuration" {
		t.Fatalf("change keys = %v, want [configuration]", keys)
	}
}

func TestDashboardAttentionAcceptLanguageEnglish(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	ctx := context.Background()
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	createNamedInstance(t, st, "i1", "Alpha")
	if err := st.UpsertAgent(ctx, "ag1", "i1", "1.0", now.Add(-10*time.Minute)); err != nil {
		t.Fatal(err)
	}
	w := requestWithLanguage(h, http.MethodGet, "/api/dashboard?range=24h", "", testAdminToken, "en")
	if w.Code != http.StatusOK {
		t.Fatalf("dashboard = %d %s", w.Code, w.Body)
	}
	body := decode[attentionDashboardBody](t, w)
	if len(body.Attention.Items) != 1 {
		t.Fatalf("attention items = %+v, want 1", body.Attention.Items)
	}
	if got, want := apiAttentionItemLine(body.Attention.Items[0]), "agent|agent_offline|critical|i1|Alpha|1|2026-02-10T10:20:00Z"; got != want {
		t.Errorf("attention item = %s, want %s", got, want)
	}
}

func TestEvidenceIncidentAcceptLanguageEnglish(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	h, st := newStorageEnv(t, t.TempDir(),
		api.WithSMTPSettings(nil, archiveMasterKey),
		api.WithClock(func() time.Time { return now }))
	inc := seedConfigPlaceholderIncident(t, st, now)
	w := requestWithLanguage(h, http.MethodGet, "/api/evidence?incident_id="+inc.ID, "", viewerToken(t, st), "en")
	if w.Code != http.StatusOK {
		t.Fatalf("evidence = %d %s", w.Code, w.Body)
	}
	pkg := readEvidenceZip(t, w.Body.Bytes())
	keys := configChangeKeys(t, pkg.entries["incident.json"])
	if len(keys) != 1 || keys[0] != "configuration" {
		t.Fatalf("change keys = %v, want [configuration]", keys)
	}
}
