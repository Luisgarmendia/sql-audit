package api_test

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/store"
)

type templateJSON struct {
	ID            string                  `json:"key"`
	Name          struct{ ES, EN string } `json:"name"`
	Explanation   struct{ ES, EN string } `json:"explanation"`
	Severity      string                  `json:"severity"`
	Filter        map[string]any          `json:"filter"`
	GroupBy       []string                `json:"group_by"`
	Threshold     int                     `json:"threshold"`
	WindowSeconds int                     `json:"window_seconds"`
	Categories    []string                `json:"categories"`
	Inputs        []struct {
		Name     string `json:"name"`
		Required bool   `json:"required"`
	} `json:"inputs"`
	Active       bool    `json:"active"`
	RuleID       *string `json:"rule_id"`
	RuleEnabled  *bool   `json:"rule_enabled"`
	CoverageGaps []struct {
		InstanceID        string   `json:"instance_id"`
		MissingCategories []string `json:"missing_categories"`
		MissingData       []string `json:"missing_data"`
		Message           string   `json:"message"`
	} `json:"coverage_gaps"`
}

func listTemplates(t *testing.T, h http.Handler) map[string]templateJSON {
	t.Helper()
	w := alarmReq(h, "GET", "/api/alarm-templates", "")
	if w.Code != http.StatusOK {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	out := map[string]templateJSON{}
	for _, x := range decode[[]templateJSON](t, w) {
		out[x.ID] = x
	}
	return out
}

func TestAlarmTemplates(t *testing.T) {
	st := mustStore(t)
	ctx := context.Background()
	for id, cats := range map[string]string{"all": "", "partial": "login,permission"} {
		if err := st.CreateInstance(ctx, store.InstanceRecord{ID: id, Name: id, Engine: "sql_server", Categories: cats}); err != nil {
			t.Fatal(err)
		}
	}
	at := time.Now().UTC().Add(-time.Minute)
	if err := st.Insert(ctx, store.Event{ID: "d1", OccurredAt: at, ReceivedAt: at, InstanceID: "all", Engine: "sql_server",
		Category: "ddl", Action: "DROP_TABLE", Principal: "bob", Success: true, Severity: "info", SessionID: "s",
		SequenceNo: 1, Raw: "{}"}); err != nil {
		t.Fatal(err)
	}
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)

	list := listTemplates(t, h)
	if len(list) != 23 {
		t.Fatalf("templates = %d, want 23", len(list))
	}
	login := list["login"]
	if login.Active || login.RuleID != nil || login.Name.ES == "" || login.Name.EN == "" || login.Explanation.ES == "" ||
		login.Severity == "" || login.Threshold != 1 || login.WindowSeconds != 600 || len(login.GroupBy) == 0 || login.Filter["statement"] == nil {
		t.Errorf("login = %+v", login)
	}
	if len(login.CoverageGaps) != 1 || login.CoverageGaps[0].InstanceID != "partial" ||
		strings.Join(login.CoverageGaps[0].MissingCategories, ",") != "ddl" {
		t.Errorf("login gaps = %+v", login.CoverageGaps)
	}
	if len(list["brute"].CoverageGaps) != 0 || list["brute"].CoverageGaps == nil {
		t.Errorf("brute gaps = %#v", list["brute"].CoverageGaps)
	}
	required := map[string]bool{}
	for _, in := range list["ssms"].Inputs {
		required[in.Name] = in.Required
	}
	if !required["accounts"] || required["threshold"] {
		t.Errorf("ssms inputs = %+v", list["ssms"].Inputs)
	}
	noRules := func() {
		t.Helper()
		if rs, _ := st.ListRules(ctx); len(rs) != 0 {
			t.Fatalf("rules = %+v, want none", rs)
		}
	}
	noRules()

	for _, c := range []struct {
		method, path, body string
		code               int
		msg                string
	}{
		{"POST", "/api/alarm-templates/restore/activate", `{}`, 400, "accounts is required"},
		{"POST", "/api/alarm-templates/ssms/preview", `{}`, 400, "accounts is required"},
		{"POST", "/api/alarm-templates/drop/activate", `{"threshold":0}`, 400, "threshold must be positive"},
		{"POST", "/api/alarm-templates/drop/activate", `{"silence_minutes":-1}`, 400, "silence_minutes must be non-negative"},
		{"POST", "/api/alarm-templates/drop/activate", `{"channel_ids":["nope"]}`, 400, "channel_ids must reference"},
		{"POST", "/api/alarm-templates/drop/activate", `{"filter":{}}`, 400, "invalid JSON body"},
		{"POST", "/api/alarm-templates/drop/preview", `{"range":"2y"}`, 400, "range must be"},
		{"POST", "/api/alarm-templates/nope/activate", `{}`, 404, "alarm template not found"},
		{"POST", "/api/alarm-templates/nope/preview", `{}`, 404, "alarm template not found"},
		{"GET", "/api/alarm-templates/drop/activate", "", 405, "method not allowed"},
		{"POST", "/api/alarm-templates", `{}`, 405, "method not allowed"},
		{"POST", "/api/alarm-templates/drop/other", `{}`, 404, "not found"},
	} {
		w := alarmReq(h, c.method, c.path, c.body)
		if w.Code != c.code || !strings.Contains(w.Body.String(), c.msg) {
			t.Errorf("%s %s %s = %d %s, want %d %q", c.method, c.path, c.body, w.Code, w.Body, c.code, c.msg)
		}
	}
	noRules()

	w := alarmReq(h, "POST", "/api/alarm-templates/drop/preview", `{"range":"1h"}`)
	if w.Code != http.StatusOK {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	preview := decode[struct {
		Matched         int64 `json:"matched"`
		BreachingGroups int   `json:"breaching_groups"`
	}](t, w)
	if preview.Matched != 1 || preview.BreachingGroups != 1 {
		t.Errorf("preview = %+v", preview)
	}
	w = alarmReq(h, "POST", "/api/alarm-templates/drop/preview", `{"range":"1h","exclude_principals":["BOB"]}`)
	if got := decode[struct{ Matched int64 }](t, w); w.Code != http.StatusOK || got.Matched != 0 {
		t.Errorf("preview with exclusion = %d %s", w.Code, w.Body)
	}
	noRules()

	w = alarmReq(h, "POST", "/api/alarm-templates/drop/activate", `{"threshold":3,"silence_minutes":5}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("activate = %d %s", w.Code, w.Body)
	}
	type ruleJSON struct {
		ID             string `json:"id"`
		Name           string `json:"name"`
		TemplateID     string `json:"template_key"`
		Threshold      int    `json:"threshold"`
		SilenceMinutes int    `json:"silence_minutes"`
		Enabled        bool   `json:"enabled"`
	}
	rule := decode[ruleJSON](t, w)
	if rule.TemplateID != "drop" || rule.Threshold != 3 || rule.SilenceMinutes != 5 || !rule.Enabled || rule.Name != list["drop"].Name.ES {
		t.Errorf("rule = %+v", rule)
	}

	w = alarmReq(h, "POST", "/api/alarm-templates/drop/activate", `{"name":"again"}`)
	if w.Code != http.StatusConflict || !strings.Contains(w.Body.String(), "alarm template already active") {
		t.Errorf("second activation = %d %s", w.Code, w.Body)
	}
	if rs, _ := st.ListRules(ctx); len(rs) != 1 {
		t.Errorf("rules = %d, want 1", len(rs))
	}

	// an existing client's PUT, which knows nothing about template_key
	w = alarmReq(h, "PUT", "/api/alarm-rules/"+rule.ID,
		`{"name":"edited","filter":{"action":"DROP_TABLE"},"group_by":["principal"],"threshold":2,"window_seconds":60,"enabled":false}`)
	if got := decode[ruleJSON](t, w); w.Code != http.StatusOK || got.TemplateID != "drop" || got.Name != "edited" {
		t.Errorf("update = %d %s", w.Code, w.Body)
	}
	drop := listTemplates(t, h)["drop"]
	if !drop.Active || drop.RuleID == nil || *drop.RuleID != rule.ID || drop.RuleEnabled == nil || *drop.RuleEnabled {
		t.Errorf("drop after activation = %+v", drop)
	}

	if w := alarmReq(h, "DELETE", "/api/alarm-rules/"+rule.ID, ""); w.Code != http.StatusNoContent {
		t.Fatalf("delete = %d", w.Code)
	}
	if listTemplates(t, h)["drop"].Active {
		t.Error("deleted rule still reported active")
	}
	// a rule made the old way has no template_key field
	w = alarmReq(h, "POST", "/api/alarm-rules", s5Rule)
	if _, ok := rawFields(t, w)["template_key"]; ok || w.Code != http.StatusCreated {
		t.Errorf("plain rule = %d %s", w.Code, w.Body)
	}
}

func TestAlarmTemplateActivationDefaultNameUsesRequestLanguage(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	st := mustStore(t)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	w := alarmReq(withToken(api.NewHandler(st, log, testAdminToken, api.WithLanguage(i18n.EN))),
		"POST", "/api/alarm-templates/drop/activate", `{}`)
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
