package api_test

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

type exEv struct {
	principal, db, action, category, object, ip, app, host string
	failed                                                 bool
}

func exSeed(t *testing.T, st *store.Store, events ...exEv) {
	t.Helper()
	now := time.Now().UTC()
	opt := func(s string) *string {
		if s == "" {
			return nil
		}
		return &s
	}
	for i, e := range events {
		if e.action == "" {
			e.action, e.category = "SELECT", "dml"
		}
		raw := "{}"
		if e.host != "" {
			raw = fmt.Sprintf(`{"host_name":%q}`, e.host)
		}
		if err := st.Insert(context.Background(), store.Event{
			ID: fmt.Sprintf("ev%d", i), OccurredAt: now.Add(-time.Duration(i+1) * time.Minute), ReceivedAt: now,
			InstanceID: "i1", Engine: "sqlserver", Category: e.category, Action: e.action, Principal: e.principal,
			DatabaseName: opt(e.db), ObjectName: opt(e.object), ClientHost: opt(e.ip), ApplicationName: opt(e.app),
			Success: !e.failed, Severity: "info", SessionID: "s", SequenceNo: uint64(i + 1), Raw: raw,
		}); err != nil {
			t.Fatal(err)
		}
	}
}

func exConds(pairs ...string) string {
	var out []string
	for i := 0; i < len(pairs); i += 2 {
		out = append(out, fmt.Sprintf(`{"field":%q,"pattern":%q}`, pairs[i], pairs[i+1]))
	}
	return "[" + strings.Join(out, ",") + "]"
}

type exPreview struct {
	Matched    int64 `json:"matched"`
	Total      int64 `json:"total"`
	Conditions []struct {
		Field   string `json:"field"`
		Pattern string `json:"pattern"`
		Matched int64  `json:"matched"`
	} `json:"conditions"`
	Samples  []map[string]any `json:"samples"`
	Events   []map[string]any `json:"events"`
	Warnings []struct {
		Code     string   `json:"code"`
		Count    int64    `json:"count"`
		Accounts []string `json:"accounts"`
	} `json:"warnings"`
	AlarmRules []struct {
		ID     string `json:"id"`
		Name   string `json:"name"`
		Events int64  `json:"events"`
	} `json:"alarm_rules"`
}

func TestExclusionCombinedRuleLifecycle(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")

	w := exReq(h, "POST", "/api/exclusions", `{"scope":"global","conditions":`+exConds("principal", "svc", "database", "sales")+`}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	got := exDecode[map[string]any](t, w)
	if got["field"] != "" || got["pattern"] != "" || len(got["conditions"].([]any)) != 2 ||
		got["created_by"] != "admin" || got["updated_by"] != "admin" || got["server_side"] != false {
		t.Fatalf("created = %v", got)
	}
	id := got["id"].(string)

	w = exReq(h, "PATCH", "/api/exclusions/"+id, `{"conditions":`+exConds("principal", "svc", "principal", "*c", "host_name", "WS1")+`}`)
	if w.Code != 200 || len(exDecode[map[string]any](t, w)["conditions"].([]any)) != 3 {
		t.Fatalf("patch conditions = %d %s", w.Code, w.Body)
	}
	if w := exReq(h, "PATCH", "/api/exclusions/"+id, `{"pattern":"x"}`); w.Code != 400 || !strings.Contains(w.Body.String(), "conditions") {
		t.Fatalf("patch pattern on combined = %d %s", w.Code, w.Body)
	}

	// A one-condition rule sent as conditions is an ordinary rule.
	w = exReq(h, "POST", "/api/exclusions", `{"scope":"global","conditions":`+exConds("principal", "svc_*")+`}`)
	one := exDecode[map[string]any](t, w)
	if w.Code != 201 || one["field"] != "principal" || one["pattern"] != "svc_*" || one["server_side"] != false {
		t.Fatalf("one condition = %d %v", w.Code, one)
	}

	for name, body := range map[string]string{
		"exact duplicate": `{"scope":"global","conditions":` + exConds("principal", "a", "principal", "a") + `}`,
		"both forms":      `{"scope":"global","field":"principal","pattern":"a","conditions":` + exConds("database", "b") + `}`,
		"empty list":      `{"scope":"global","conditions":[]}`,
		"unknown field":   `{"scope":"global","conditions":` + exConds("principal", "a", "nope", "b") + `}`,
		"empty pattern":   `{"scope":"global","conditions":` + exConds("principal", "a", "database", "") + `}`,
		"over the limit":  `{"scope":"global","conditions":` + exMany(2001) + `}`,
	} {
		before := exReq(h, "GET", "/api/exclusions", "").Body.String()
		if w := exReq(h, "POST", "/api/exclusions", body); w.Code != 400 {
			t.Errorf("%s = %d %s", name, w.Code, w.Body)
		}
		if after := exReq(h, "GET", "/api/exclusions", "").Body.String(); after != before {
			t.Errorf("%s changed the stored rules", name)
		}
	}

	if w := exReq(h, "DELETE", "/api/exclusions/"+id, ""); w.Code != 204 {
		t.Fatalf("delete = %d %s", w.Code, w.Body)
	}
}

func exMany(n int) string {
	pairs := make([]string, 0, 2*n)
	for i := 0; i < n; i++ {
		pairs = append(pairs, "principal", fmt.Sprintf("*%d*", i))
	}
	return exConds(pairs...)
}

func TestExclusionParameterLimit(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	exAddInstance(t, st, "i2")
	post := func(body string) (int, string) {
		w := exReq(h, "POST", "/api/exclusions", body)
		return w.Code, w.Body.String()
	}
	if code, body := post(`{"scope":"global","conditions":` + exMany(1500) + `}`); code != 201 {
		t.Fatalf("global 1500 = %d %.200s", code, body)
	}
	if code, body := post(`{"scope":"instance","instance_id":"i1","conditions":` + exMany(490) + `}`); code != 201 {
		t.Fatalf("i1 490 = %d %.200s", code, body)
	}
	// i1 has 10 left; another instance is independent.
	code, body := post(`{"scope":"instance","instance_id":"i1","conditions":` + exMany(20) + `}`)
	if code != 400 || !strings.Contains(body, "1990 of 2000") || !strings.Contains(body, "10 available") || !strings.Contains(body, "needs 20") {
		t.Fatalf("over = %d %.300s", code, body)
	}
	if code, _ := post(`{"scope":"instance","instance_id":"i2","conditions":` + exMany(500) + `}`); code != 201 {
		t.Fatalf("i2 500 = %d", code)
	}
	// A global rule counts against the fullest instance, i2 (2000 used).
	if code, body := post(`{"scope":"global","field":"principal","pattern":"a"}`); code != 400 || !strings.Contains(body, "0 available") {
		t.Fatalf("global over = %d %.300s", code, body)
	}
	// A disabled rule saves; enabling it is checked and leaves it disabled.
	code, body = post(`{"scope":"global","field":"principal","pattern":"a","enabled":false}`)
	if code != 201 {
		t.Fatalf("disabled = %d %.200s", code, body)
	}
	list := exDecode[[]map[string]any](t, exReq(h, "GET", "/api/exclusions", ""))
	id := list[len(list)-1]["id"].(string)
	if w := exReq(h, "PATCH", "/api/exclusions/"+id, `{"enabled":true}`); w.Code != 400 {
		t.Fatalf("enable = %d %s", w.Code, w.Body)
	}
	list = exDecode[[]map[string]any](t, exReq(h, "GET", "/api/exclusions", ""))
	if list[len(list)-1]["enabled"] != false {
		t.Fatalf("enabled after rejection: %v", list[len(list)-1]["enabled"])
	}
}

func TestExclusionCombinedPreview(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	exSeed(t, st,
		exEv{principal: "svc", db: "sales", host: "WS1", action: "LOGIN_FAILED", category: "login", failed: true},
		exEv{principal: "svc", db: "sales", host: "WS1", action: "GRANT", category: "permission"},
		exEv{principal: "svc", db: "sales", host: "WS1", action: "ALTER_SERVER_AUDIT", category: "admin"},
		exEv{principal: "svc", db: "hr", host: "WS2"},
		exEv{principal: "other", db: "sales", host: "WS1"},
		exEv{principal: "boss", db: "sales", host: "WS9", action: "ADD_MEMBER", category: "permission"},
	)
	ctx := context.Background()
	for _, r := range []store.AlarmRule{
		{ID: "a1", Name: "failed logins", Filter: store.AlarmFilter{Action: "LOGIN_FAILED"}, Enabled: true},
		{ID: "a2", Name: "disabled", Filter: store.AlarmFilter{Action: "LOGIN_FAILED"}},
		{ID: "a3", Name: "elsewhere", Filter: store.AlarmFilter{Action: "DROP_TABLE"}, Enabled: true},
	} {
		r.GroupBy, r.Threshold, r.WindowSeconds, r.NotifyChannel = []string{"principal"}, 1, 60, "webhook"
		r.NotifyTarget = "https://example.com/hook"
		if _, err := st.CreateRule(ctx, r, time.Now()); err != nil {
			t.Fatal(err)
		}
	}

	w := exReq(h, "POST", "/api/exclusions/preview", `{"conditions":`+exConds("principal", "svc", "database", "sales", "host_name", "WS1")+`}`)
	if w.Code != 200 {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	p := exDecode[exPreview](t, w)
	if p.Matched != 3 || p.Total != 6 || len(p.Events) != 3 || len(p.Samples) != 0 {
		t.Fatalf("preview = %s", w.Body)
	}
	var per []int64
	for _, c := range p.Conditions {
		per = append(per, c.Matched)
	}
	if fmt.Sprint(per) != "[4 5 4]" {
		t.Fatalf("per condition = %v", per)
	}
	codes := map[string]int64{}
	for _, x := range p.Warnings {
		codes[x.Code] = x.Count
	}
	if fmt.Sprint(codes) != "map[audit_changes:1 failed_logins:1 permission_changes:1]" {
		t.Fatalf("warnings = %v", codes)
	}
	if len(p.AlarmRules) != 1 || p.AlarmRules[0].Name != "failed logins" || p.AlarmRules[0].Events != 1 {
		t.Fatalf("alarm rules = %+v", p.AlarmRules)
	}

	// Every event of an account with administrative actions.
	p = exDecode[exPreview](t, exReq(h, "POST", "/api/exclusions/preview", `{"field":"principal","pattern":"svc"}`))
	var accounts []string
	for _, x := range p.Warnings {
		if x.Code == "admin_account" {
			accounts = x.Accounts
		}
	}
	if p.Matched != 4 || fmt.Sprint(accounts) != "[svc]" || len(p.Samples) != 1 || len(p.Conditions) != 1 {
		t.Fatalf("single preview = %+v", p)
	}
}

func TestExclusionPreviewWarnsAboutPatternsThatMatchAnything(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	exSeed(t, st, exEv{principal: "a"}, exEv{principal: "b", app: "x"})
	w := exReq(h, "POST", "/api/exclusions/preview", `{"field":"application","pattern":"*"}`)
	if !strings.Contains(w.Body.String(), `"warnings":[{"code":"matches_any_value","count":2,"fields":["application"]}]`) {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
}

func TestExclusionPreviewTooSlowAnswersClearly(t *testing.T) {
	w := httptest.NewRecorder()
	api.WriteExclusionError(w, fmt.Errorf("%w after 20s", store.ErrExclusionPreviewTooSlow))
	if w.Code != http.StatusUnprocessableEntity || !strings.Contains(w.Body.String(), "took too long after 20s") {
		t.Fatalf("answer = %d %s", w.Code, w.Body)
	}
}

func TestExclusionPreviewSaysWhatItCovered(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	exSeed(t, st, exEv{principal: "a"})
	before := time.Now().UTC().Add(-24 * time.Hour)
	w := exReq(h, "POST", "/api/exclusions/preview", `{"field":"principal","pattern":"a"}`)
	got := exDecode[map[string]any](t, w)
	from, err := time.Parse(time.RFC3339Nano, fmt.Sprint(got["covered_from"]))
	if got["partial"] != false || err != nil || from.Before(before) || from.After(before.Add(time.Minute)) {
		t.Fatalf("preview = %s", w.Body)
	}
}
