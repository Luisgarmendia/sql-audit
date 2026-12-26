package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

const s5Rule = `{"name":"failed logins","filter":{"category":"login","action":"LOGIN_FAILED"},
"group_by":["principal","instance_id"],"threshold":5,"window_seconds":600,"notify_channel":"log"}`

func alarmReq(h http.Handler, method, target, body string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "127.0.0.1:8080"
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func decode[T any](t *testing.T, w *httptest.ResponseRecorder) T {
	t.Helper()
	var v T
	if err := json.Unmarshal(w.Body.Bytes(), &v); err != nil {
		t.Fatalf("decode %q: %v", w.Body.String(), err)
	}
	return v
}

func rawFields(t *testing.T, w *httptest.ResponseRecorder) map[string]json.RawMessage {
	t.Helper()
	return decode[map[string]json.RawMessage](t, w)
}

func TestAlarmRoutesRequireToken(t *testing.T) {
	h := api.NewHandler(mustStore(t), slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)
	for _, rt := range [][2]string{
		{"GET", "/api/alarm-rules"}, {"POST", "/api/alarm-rules"}, {"PATCH", "/api/alarm-rules/x"},
		{"DELETE", "/api/alarm-rules/x"}, {"GET", "/api/incidents"},
		{"POST", "/api/alarm-rules/preview"}, {"GET", "/api/alarm-rules/x/preview"},
		{"GET", "/api/incidents?rule_id=x&status=all"},
		{"POST", "/api/incidents/x/ack"}, {"POST", "/api/incidents/x/resolve"},
	} {
		r := httptest.NewRequest(rt[0], rt[1], nil)
		r.Host = "127.0.0.1:8080"
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != http.StatusUnauthorized {
			t.Errorf("%s %s without token = %d, want 401", rt[0], rt[1], w.Code)
		}
	}
}

func mustStore(t *testing.T) *store.Store {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "a.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return st
}

func newTestHandlerWithOptions(t *testing.T, opts ...api.Option) (http.Handler, *store.Store) {
	t.Helper()
	st := mustStore(t)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return withToken(api.NewHandler(st, log, testAdminToken, opts...)), st
}

func TestAlarmRuleHostCheckApplies(t *testing.T) {
	h, _ := newTestHandler(t)
	r := httptest.NewRequest("GET", "/api/alarm-rules", nil)
	r.Host = "evil.example.com"
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusForbidden {
		t.Fatalf("status = %d, want 403", w.Code)
	}
}

func TestAlarmRuleCreateListPatchDelete(t *testing.T) {
	h, _ := newTestHandler(t)
	if w := alarmReq(h, "GET", "/api/alarm-rules", ""); w.Code != 200 || strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("empty list = %d %q", w.Code, w.Body)
	}
	w := alarmReq(h, "POST", "/api/alarm-rules", s5Rule)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	f := rawFields(t, w)
	for _, k := range []string{"id", "name", "filter", "group_by", "threshold", "window_seconds", "notify_channel", "notify_target", "enabled", "created_at"} {
		if _, ok := f[k]; !ok {
			t.Errorf("response missing %q: %s", k, w.Body)
		}
	}
	type rule struct {
		ID            string   `json:"id"`
		Name          string   `json:"name"`
		GroupBy       []string `json:"group_by"`
		Threshold     int      `json:"threshold"`
		WindowSeconds int      `json:"window_seconds"`
		NotifyChannel string   `json:"notify_channel"`
		Enabled       bool     `json:"enabled"`
		Filter        struct {
			Category string `json:"category"`
			Action   string `json:"action"`
		} `json:"filter"`
	}
	r := decode[rule](t, w)
	if r.ID == "" || r.Name != "failed logins" || r.Threshold != 5 || r.WindowSeconds != 600 ||
		!r.Enabled || r.Filter.Category != "login" || r.Filter.Action != "LOGIN_FAILED" ||
		strings.Join(r.GroupBy, ",") != "principal,instance_id" || r.NotifyChannel != "log" {
		t.Fatalf("rule = %+v", r)
	}
	if l := decode[[]rule](t, alarmReq(h, "GET", "/api/alarm-rules", "")); len(l) != 1 || l[0].ID != r.ID {
		t.Fatalf("list = %+v", l)
	}

	w = alarmReq(h, "PATCH", "/api/alarm-rules/"+r.ID, `{"enabled":false}`)
	if w.Code != 200 || decode[rule](t, w).Enabled {
		t.Fatalf("patch = %d %s", w.Code, w.Body)
	}
	if l := decode[[]rule](t, alarmReq(h, "GET", "/api/alarm-rules", "")); l[0].Enabled {
		t.Fatalf("patch not persisted")
	}
	if w := alarmReq(h, "PATCH", "/api/alarm-rules/"+r.ID, `{"enabled":true,"x":1}`); w.Code != 400 {
		t.Fatalf("patch unknown field = %d", w.Code)
	}
	if w := alarmReq(h, "PATCH", "/api/alarm-rules/"+r.ID, `{}`); w.Code != 400 {
		t.Fatalf("patch without enabled = %d", w.Code)
	}
	if w := alarmReq(h, "PATCH", "/api/alarm-rules/nope", `{"enabled":true}`); w.Code != 404 {
		t.Fatalf("patch missing = %d", w.Code)
	}
	if w := alarmReq(h, "DELETE", "/api/alarm-rules/"+r.ID, ""); w.Code != 204 || w.Body.Len() != 0 {
		t.Fatalf("delete = %d %q", w.Code, w.Body)
	}
	if w := alarmReq(h, "DELETE", "/api/alarm-rules/"+r.ID, ""); w.Code != 404 {
		t.Fatalf("delete again = %d", w.Code)
	}
	if l := decode[[]rule](t, alarmReq(h, "GET", "/api/alarm-rules", "")); len(l) != 0 {
		t.Fatalf("list after delete = %+v", l)
	}
}

func TestAlarmRuleCreateRejections(t *testing.T) {
	ok := func(mod string) string {
		return strings.Replace(`{"name":"n","filter":{},"group_by":["principal"],"threshold":5,"window_seconds":60,"notify_channel":"log"MOD}`, "MOD", mod, 1)
	}
	tests := []struct {
		name, ctype, body string
		want              int
	}{
		{"bad json", "application/json", "{", 400},
		{"unknown field", "application/json", ok(`,"bogus":1`), 400},
		{"unknown filter field", "application/json", strings.Replace(ok(""), `"filter":{}`, `"filter":{"x":1}`, 1), 400},
		{"empty name", "application/json", strings.Replace(ok(""), `"name":"n"`, `"name":" "`, 1), 400},
		{"bad group_by", "application/json", strings.Replace(ok(""), `"principal"`, `"category"`, 1), 400},
		{"empty group_by", "application/json", strings.Replace(ok(""), `["principal"]`, `[]`, 1), 400},
		{"zero threshold", "application/json", strings.Replace(ok(""), `"threshold":5`, `"threshold":0`, 1), 400},
		{"zero window", "application/json", strings.Replace(ok(""), `"window_seconds":60`, `"window_seconds":0`, 1), 400},
		{"bad channel", "application/json", strings.Replace(ok(""), `"log"`, `"sms"`, 1), 400},
		{"webhook without target", "application/json", strings.Replace(ok(""), `"log"`, `"webhook"`, 1), 400},
		{"webhook ftp target", "application/json", strings.Replace(ok(`,"notify_target":"ftp://x"`), `"log"`, `"webhook"`, 1), 400},
		{"too large", "application/json", ok(`,"notify_target":"` + strings.Repeat("a", 70<<10) + `"`), 413},
		{"wrong content type", "text/plain", ok(""), 415},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			h, _ := newTestHandler(t)
			r := httptest.NewRequest("POST", "/api/alarm-rules", strings.NewReader(tt.body))
			r.Host = "127.0.0.1:8080"
			r.Header.Set("Content-Type", tt.ctype)
			w := httptest.NewRecorder()
			h.ServeHTTP(w, r)
			if w.Code != tt.want {
				t.Fatalf("status = %d, want %d: %s", w.Code, tt.want, w.Body)
			}
			if l := alarmReq(h, "GET", "/api/alarm-rules", ""); strings.TrimSpace(l.Body.String()) != "[]" {
				t.Fatalf("rejected input stored a rule: %s", l.Body)
			}
		})
	}
	h, _ := newTestHandler(t, withChannelKey())
	w := alarmReq(h, "POST", "/api/alarm-rules", strings.Replace(ok(`,"notify_target":"https://hook.example/x"`), `"log"`, `"webhook"`, 1))
	if w.Code != 201 {
		t.Fatalf("webhook with https target = %d %s", w.Code, w.Body)
	}
}

func TestAlarmRoutesMethodsAndPaths(t *testing.T) {
	h, _ := newTestHandler(t)
	for _, rt := range [][2]string{
		{"PUT", "/api/alarm-rules"}, {"POST", "/api/incidents"}, {"GET", "/api/alarm-rules/x"},
		{"GET", "/api/incidents/x/ack"}, {"POST", "/api/incidents/x/other"}, {"DELETE", "/api/incidents/x"},
	} {
		w := alarmReq(h, rt[0], rt[1], "")
		if w.Code != 405 && w.Code != 404 {
			t.Errorf("%s %s = %d, want 404/405", rt[0], rt[1], w.Code)
		}
	}
	if w := alarmReq(h, "GET", "/api/incidents?status=bogus", ""); w.Code != 400 {
		t.Errorf("bad status = %d", w.Code)
	}
	for _, p := range []string{"ack", "resolve"} {
		if w := alarmReq(h, "POST", "/api/incidents/nope/"+p, ""); w.Code != 404 {
			t.Errorf("%s missing = %d", p, w.Code)
		}
	}
}

type incidentJSON struct {
	ID          string  `json:"id"`
	RuleID      string  `json:"rule_id"`
	RuleName    string  `json:"rule_name"`
	GroupKey    string  `json:"group_key"`
	Status      string  `json:"status"`
	EventCount  int     `json:"event_count"`
	OpenedAt    string  `json:"opened_at"`
	LastEventAt string  `json:"last_event_at"`
	ClosedAt    *string `json:"closed_at"`
}

func TestAlarmFullFlow(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	w := alarmReq(h, "POST", "/api/alarm-rules", s5Rule)
	if w.Code != 201 {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	ruleID := decode[struct {
		ID string `json:"id"`
	}](t, w).ID

	base := time.Now().UTC().Add(-2 * time.Minute)
	for i := 0; i < 5; i++ {
		if err := st.Insert(ctx, store.Event{
			ID: "f" + strconv.Itoa(i), OccurredAt: base.Add(time.Duration(i) * time.Second), ReceivedAt: base,
			InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED",
			Principal: "mallory", Severity: "high", SessionID: "s", SequenceNo: uint64(i + 1), Raw: "{}",
		}); err != nil {
			t.Fatal(err)
		}
	}
	if l := decode[[]incidentJSON](t, alarmReq(h, "GET", "/api/incidents", "")); len(l) != 0 {
		t.Fatalf("incidents before evaluate = %+v", l)
	}
	eng := rules.NewEngine(st, nil)
	eng.LogNotifier = rules.LogNotifier{Logger: slog.New(slog.NewTextHandler(io.Discard, nil))}
	if err := eng.Evaluate(ctx, time.Now().UTC()); err != nil {
		t.Fatal(err)
	}
	w = alarmReq(h, "GET", "/api/incidents", "")
	list := decode[[]incidentJSON](t, w)
	if w.Code != 200 || len(list) != 1 {
		t.Fatalf("incidents = %d %s", w.Code, w.Body)
	}
	inc := list[0]
	if inc.RuleID != ruleID || inc.RuleName != "failed logins" || inc.Status != "open" || inc.EventCount != 5 ||
		inc.GroupKey != `{"principal":"mallory","instance_id":"i1"}` || inc.ClosedAt != nil ||
		inc.OpenedAt == "" || inc.LastEventAt == "" {
		t.Fatalf("incident = %+v", inc)
	}
	if _, ok := rawFields(t, alarmReq(h, "POST", "/api/incidents/"+inc.ID+"/ack", ""))["closed_at"]; !ok {
		t.Fatalf("incident JSON lacks closed_at")
	}

	acked := decode[[]incidentJSON](t, alarmReq(h, "GET", "/api/incidents?status=ack", ""))
	if len(acked) != 1 || acked[0].Status != "ack" {
		t.Fatalf("ack list = %+v", acked)
	}
	if l := decode[[]incidentJSON](t, alarmReq(h, "GET", "/api/incidents?status=open", "")); len(l) != 0 {
		t.Fatalf("open list after ack = %+v", l)
	}
	if l := decode[[]incidentJSON](t, alarmReq(h, "GET", "/api/incidents", "")); len(l) != 1 {
		t.Fatalf("default list must include ack: %+v", l)
	}

	w = alarmReq(h, "POST", "/api/incidents/"+inc.ID+"/resolve", "")
	res := decode[incidentJSON](t, w)
	if w.Code != 200 || res.Status != "resolved" || res.ClosedAt == nil {
		t.Fatalf("resolve = %d %s", w.Code, w.Body)
	}
	if l := decode[[]incidentJSON](t, alarmReq(h, "GET", "/api/incidents", "")); len(l) != 0 {
		t.Fatalf("default list after resolve = %+v", l)
	}
	if l := decode[[]incidentJSON](t, alarmReq(h, "GET", "/api/incidents?status=resolved", "")); len(l) != 1 {
		t.Fatalf("resolved list = %+v", l)
	}
	for _, p := range []string{"ack", "resolve"} {
		if w := alarmReq(h, "POST", "/api/incidents/"+inc.ID+"/"+p, ""); w.Code != http.StatusConflict {
			t.Errorf("%s resolved = %d, want 409", p, w.Code)
		}
	}
}

func TestResolveOpenIncidentDirectly(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, "{}", 1, time.Now(), time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if w := alarmReq(h, "POST", "/api/incidents/"+inc.ID+"/resolve", ""); w.Code != 200 {
		t.Fatalf("resolve open = %d %s", w.Code, w.Body)
	}
	// ack of an already acknowledged incident is idempotent
	inc2, _ := st.OpenIncident(ctx, rule.ID, "{\"a\":1}", 1, time.Now(), time.Now())
	for i := 0; i < 2; i++ {
		if w := alarmReq(h, "POST", "/api/incidents/"+inc2.ID+"/ack", ""); w.Code != 200 {
			t.Fatalf("ack #%d = %d %s", i, w.Code, w.Body)
		}
	}
}

func TestAlarmRuleFilterNewKeysAtAPI(t *testing.T) {
	ruleBody := func(filter string) string {
		return `{"name":"n","filter":` + filter + `,"group_by":["principal"],"threshold":1,"window_seconds":60,"notify_channel":"log"}`
	}
	t.Run("valid new keys round trip", func(t *testing.T) {
		h, _ := newTestHandler(t)
		filter := `{"object":{"contains":"Clientes"},"application":"App","principal":{"in":["a","b"]},"client_host":{"prefix":"h"},"statement":{"contains":"DROP"},"action":{"ne":"x"},"success":true}`
		w := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(filter))
		if w.Code != http.StatusCreated {
			t.Fatalf("create = %d %s", w.Code, w.Body)
		}
		got := decode[struct {
			Filter map[string]json.RawMessage `json:"filter"`
		}](t, w)
		for _, k := range []string{"object", "application", "principal", "client_host", "statement", "action", "success"} {
			if _, ok := got.Filter[k]; !ok {
				t.Errorf("response filter missing %q: %s", k, w.Body)
			}
		}
	})
	for _, tc := range []struct {
		name, filter, key string
	}{
		{"unknown key", `{"bogus":"x"}`, "bogus"},
		{"unknown operator", `{"object":{"matches":"x"}}`, "object"},
		{"statement unknown operator", `{"statement":{"matches":"x"}}`, "statement"},
		{"wrong type", `{"object":1}`, "object"},
		{"empty in", `{"object":{"in":[]}}`, "object"},
		{"too many in values", `{"object":{"in":["a","b","c","d","e","f","g","h","i","j","k","l","m","n","o","p","q","r","s","t","u"]}}`, "object"},
		{"empty conditions", `{"object":[]}`, "object"},
		{"too many conditions", `{"object":[{"eq":"a"},{"contains":"a"},{"prefix":"a"},{"suffix":"a"},{"ne":"a"},{"in":["a"]},{"not_contains":"a"},{"not_prefix":"a"},{"not_suffix":"a"}]}`, "object"},
		{"repeated operator", `{"object":[{"contains":"a"},{"contains":"b"}]}`, "object"},
		{"not_in empty", `{"object":{"not_in":[]}}`, "object"},
		{"condition wrong type", `{"object":[{"suffix":1}]}`, "object"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			h, _ := newTestHandler(t)
			w := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(tc.filter))
			if w.Code != http.StatusBadRequest {
				t.Fatalf("status = %d, want 400: %s", w.Code, w.Body)
			}
			if !strings.Contains(w.Body.String(), tc.key) {
				t.Fatalf("error %s does not name key %q", w.Body, tc.key)
			}
			if l := alarmReq(h, "GET", "/api/alarm-rules", ""); strings.TrimSpace(l.Body.String()) != "[]" {
				t.Fatalf("rejected input stored a rule: %s", l.Body)
			}
		})
	}
	t.Run("conditions array round trip", func(t *testing.T) {
		h, _ := newTestHandler(t)
		filter := `{"statement":[{"contains":"DELETE"},{"not_contains":"WHERE"},{"suffix":";"}]}`
		w := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(filter))
		if w.Code != http.StatusCreated {
			t.Fatalf("create = %d %s", w.Code, w.Body)
		}
		got := decode[struct {
			Filter map[string]json.RawMessage `json:"filter"`
		}](t, w)
		var conds []map[string]string
		if err := json.Unmarshal(got.Filter["statement"], &conds); err != nil {
			t.Fatalf("statement is not an array of objects: %s (%v)", got.Filter["statement"], err)
		}
		if len(conds) != 3 || conds[0]["contains"] != "DELETE" || conds[1]["not_contains"] != "WHERE" || conds[2]["suffix"] != ";" {
			t.Fatalf("statement conditions = %v", conds)
		}
	})
}

func TestAlarmPreviewUsesNewFilterMatcher(t *testing.T) {
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	seed := func(id string, seq uint64, at time.Time, object, app, host, principal string) {
		t.Helper()
		ev := store.Event{
			ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: "login", Action: "LOGIN_FAILED", Principal: principal, Success: false,
			Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
		}
		if object != "" {
			ev.ObjectName = strPtr(object)
		}
		if app != "" {
			ev.ApplicationName = strPtr(app)
		}
		if host != "" {
			ev.ClientHost = strPtr(host)
		}
		if err := st.Insert(context.Background(), ev); err != nil {
			t.Fatal(err)
		}
	}
	seed("e1", 1, now.Add(-3*time.Minute), "Clientes", "AppUno", "HostA", "alice")
	seed("e2", 2, now.Add(-2*time.Minute), "Pedidos", "AppDos", "HostB", "bob")
	seed("e3", 3, now.Add(-time.Minute), "", "", "", "carol")
	body := `{"filter":{"object":{"contains":"cli"},"principal":{"in":["alice","bob"]}},"group_by":["principal"],"threshold":1,"window_seconds":600,"range":"24h"}`
	w := alarmReq(h, "POST", "/api/alarm-rules/preview", body)
	if w.Code != http.StatusOK {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	p := decode[alarmPreviewJSON](t, w)
	if p.Matched != 1 || p.Total != 3 || len(p.Sample) != 1 {
		t.Fatalf("matched/total/sample = %d/%d/%d, want 1/3/1", p.Matched, p.Total, len(p.Sample))
	}
	var principal string
	if err := json.Unmarshal(p.Sample[0]["principal"], &principal); err != nil || principal != "alice" {
		t.Fatalf("sample principal = %q (%v)", principal, err)
	}
	more := []struct {
		name, filter string
		want         int
	}{
		{"conditions array AND", `{"object":[{"contains":"cli"},{"not_contains":"ped"}]}`, 1},
		{"conditions array no match", `{"object":[{"contains":"cli"},{"prefix":"ped"}]}`, 0},
		{"negation over absent field", `{"client_host":{"not_contains":"host"}}`, 0},
		{"ne over absent field", `{"client_host":{"ne":"HostA"}}`, 1},
		{"not_in over absent field", `{"client_host":{"not_in":["HostA","HostB"]}}`, 0},
	}
	for _, tc := range more {
		t.Run(tc.name, func(t *testing.T) {
			body := `{"filter":` + tc.filter + `,"group_by":["principal"],"threshold":1,"window_seconds":600,"range":"24h"}`
			w := alarmReq(h, "POST", "/api/alarm-rules/preview", body)
			if w.Code != http.StatusOK {
				t.Fatalf("preview = %d %s", w.Code, w.Body)
			}
			if got := decode[alarmPreviewJSON](t, w); got.Matched != tc.want || got.Total != 3 {
				t.Fatalf("matched/total = %d/%d, want %d/3", got.Matched, got.Total, tc.want)
			}
		})
	}
	w = alarmReq(h, "POST", "/api/alarm-rules/preview",
		`{"filter":{"object":[]},"group_by":["principal"],"threshold":1,"window_seconds":600}`)
	if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), "object") {
		t.Fatalf("empty conditions preview = %d %s, want 400 naming object", w.Code, w.Body)
	}
}

func TestAlarmRuleSilenceMinutesJSONAndPatch(t *testing.T) {
	h, _ := newTestHandler(t)
	type ruleJSON struct {
		ID             string `json:"id"`
		Enabled        bool   `json:"enabled"`
		SilenceMinutes int    `json:"silence_minutes"`
	}
	createBody := strings.TrimSuffix(s5Rule, "}") + `,"silence_minutes":15}`
	w := alarmReq(h, "POST", "/api/alarm-rules", createBody)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	if _, ok := rawFields(t, w)["silence_minutes"]; !ok {
		t.Fatalf("response missing silence_minutes: %s", w.Body)
	}
	r := decode[ruleJSON](t, w)
	if r.ID == "" || r.SilenceMinutes != 15 || !r.Enabled {
		t.Fatalf("created rule = %+v", r)
	}

	if got := decode[[]ruleJSON](t, alarmReq(h, "GET", "/api/alarm-rules", "")); len(got) != 1 || got[0].SilenceMinutes != 15 {
		t.Fatalf("list = %+v", got)
	}
	w = alarmReq(h, "PATCH", "/api/alarm-rules/"+r.ID, `{"silence_minutes":5}`)
	if w.Code != http.StatusOK {
		t.Fatalf("patch silence = %d %s", w.Code, w.Body)
	}
	if got := decode[ruleJSON](t, w); got.SilenceMinutes != 5 || !got.Enabled {
		t.Fatalf("patched rule = %+v", got)
	}

	w = alarmReq(h, "PATCH", "/api/alarm-rules/"+r.ID, `{"enabled":false,"silence_minutes":7}`)
	if w.Code != http.StatusOK {
		t.Fatalf("patch both = %d %s", w.Code, w.Body)
	}
	if got := decode[ruleJSON](t, w); got.SilenceMinutes != 7 || got.Enabled {
		t.Fatalf("patched both = %+v", got)
	}

	if w := alarmReq(h, "PATCH", "/api/alarm-rules/"+r.ID, `{"silence_minutes":-1}`); w.Code != http.StatusBadRequest {
		t.Fatalf("patch negative silence = %d %s", w.Code, w.Body)
	}
	if got := decode[[]ruleJSON](t, alarmReq(h, "GET", "/api/alarm-rules", "")); len(got) != 1 || got[0].SilenceMinutes != 7 || got[0].Enabled {
		t.Fatalf("rejected patch changed rule: %+v", got)
	}
	if w := alarmReq(h, "PATCH", "/api/alarm-rules/nope", `{"silence_minutes":1}`); w.Code != http.StatusNotFound {
		t.Fatalf("patch missing silence = %d %s", w.Code, w.Body)
	}

	w = alarmReq(h, "POST", "/api/alarm-rules", s5Rule)
	if w.Code != http.StatusCreated {
		t.Fatalf("create default = %d %s", w.Code, w.Body)
	}
	if _, ok := rawFields(t, w)["silence_minutes"]; !ok || decode[ruleJSON](t, w).SilenceMinutes != 0 {
		t.Fatalf("default silence response = %s", w.Body)
	}
}

func notifyRuleBody(channel, target, extra string) string {
	body := `{"name":"n","filter":{},"group_by":["principal"],"threshold":5,"window_seconds":60,"notify_channel":"` + channel + `"`
	if target != "" {
		body += `,"notify_target":"` + target + `"`
	}
	return body + extra + "}"
}

func TestAlarmRuleNotificationValidation(t *testing.T) {
	rejections := []struct {
		name, body string
	}{
		{"negative silence", notifyRuleBody("log", "", `,"silence_minutes":-1`)},
		{"bad channel", notifyRuleBody("sms", "", "")},
		{"email without target", notifyRuleBody("email", "", "")},
		{"email blank target", notifyRuleBody("email", "   ", "")},
		{"email malformed", notifyRuleBody("email", "not-an-email", "")},
		{"email missing domain", notifyRuleBody("email", "ops@", "")},
		{"email missing local", notifyRuleBody("email", "@example.com", "")},
		{"email trailing comma", notifyRuleBody("email", "ops@example.com,", "")},
		{"email bad second address", notifyRuleBody("email", "ops@example.com, nope", "")},
		{"slack without target", notifyRuleBody("slack", "", "")},
		{"slack ftp target", notifyRuleBody("slack", "ftp://hooks.example/x", "")},
		{"slack malformed target", notifyRuleBody("slack", "not-a-url", "")},
		{"slack loopback target", notifyRuleBody("slack", "http://127.0.0.1:8080/hook", "")},
		{"slack private target", notifyRuleBody("slack", "http://10.0.0.5/hook", "")},
		{"webhook link-local target", notifyRuleBody("webhook", "http://169.254.169.254/latest", "")},
	}
	for _, tt := range rejections {
		t.Run(tt.name, func(t *testing.T) {
			h, _ := newTestHandlerWithOptions(t, api.WithSMTPSettings(rules.NewSMTPSettings(rules.SMTPConfig{Host: "smtp.example.com"}), channelMasterKey))
			w := alarmReq(h, "POST", "/api/alarm-rules", tt.body)
			if w.Code != http.StatusBadRequest {
				t.Fatalf("status = %d, want 400: %s", w.Code, w.Body)
			}
			if l := alarmReq(h, "GET", "/api/alarm-rules", ""); strings.TrimSpace(l.Body.String()) != "[]" {
				t.Fatalf("rejected input stored a rule: %s", l.Body)
			}
		})
	}

	valid := []struct {
		name, channel, target string
	}{
		{"email list", "email", "ops@example.com, oncall@example.com"},
		{"email basic form", "email", "a@b"},
		{"slack https url", "slack", "https://hooks.slack.com/services/T000/B000/XXX"},
	}
	for _, tt := range valid {
		t.Run(tt.name, func(t *testing.T) {
			h, _ := newTestHandlerWithOptions(t, api.WithSMTPSettings(rules.NewSMTPSettings(rules.SMTPConfig{Host: "smtp.example.com"}), channelMasterKey))
			w := alarmReq(h, "POST", "/api/alarm-rules", notifyRuleBody(tt.channel, tt.target, ""))
			if w.Code != http.StatusCreated {
				t.Fatalf("status = %d, want 201: %s", w.Code, w.Body)
			}
			got := decode[struct {
				NotifyChannel string `json:"notify_channel"`
				NotifyTarget  string `json:"notify_target"`
			}](t, w)
			wantTarget := tt.target
			if tt.channel != "email" {
				wantTarget = "" // URL targets are never returned
			}
			if got.NotifyChannel != tt.channel || got.NotifyTarget != wantTarget {
				t.Fatalf("response = %+v", got)
			}
		})
	}
}

func seedPreviewAPIEvent(t *testing.T, st *store.Store, id string, seq uint64, at time.Time, inst, db, category, action, principal string, success bool) {
	t.Helper()
	ev := store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: inst, Engine: "sql_server",
		Category: category, Action: action, Principal: principal, Success: success,
		Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
	}
	if db != "" {
		ev.DatabaseName = strPtr(db)
	}
	if err := st.Insert(context.Background(), ev); err != nil {
		t.Fatal(err)
	}
}

type alarmPreviewGroupJSON struct {
	Key       json.RawMessage `json:"key"`
	Count     int             `json:"count"`
	LastAt    string          `json:"last_at"`
	Breaching bool            `json:"breaching"`
}

type alarmPreviewJSON struct {
	Range struct {
		From string `json:"from"`
		To   string `json:"to"`
	} `json:"range"`
	Matched         int                          `json:"matched"`
	Total           int                          `json:"total"`
	Threshold       int                          `json:"threshold"`
	WindowSeconds   int                          `json:"window_seconds"`
	GroupBy         []string                     `json:"group_by"`
	Groups          []alarmPreviewGroupJSON      `json:"groups"`
	BreachingGroups int                          `json:"breaching_groups"`
	Sample          []map[string]json.RawMessage `json:"sample"`
}

func TestAlarmPreviewRangesMatchedTotalAndSample(t *testing.T) {
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	events := []struct {
		id     string
		at     time.Time
		cat    string
		action string
	}{
		{"e1", now.Add(-30 * time.Minute), "login", "LOGIN_FAILED"},
		{"e2", now.Add(-3 * time.Hour), "login", "LOGIN_FAILED"},
		{"e3", now.Add(-72 * time.Hour), "login", "LOGIN_FAILED"},
		{"e4", now.Add(-40 * 24 * time.Hour), "login", "LOGIN_FAILED"},
		{"e5", now.Add(-10 * time.Minute), "ddl", "CREATE_TABLE"},
		{"e6", now.Add(-2 * time.Hour), "login", "LOGIN_SUCCESS"},
		{"e7", now.Add(-50 * 24 * time.Hour), "ddl", "CREATE_TABLE"},
	}
	for i, e := range events {
		seedPreviewAPIEvent(t, st, e.id, uint64(i+1), e.at, "i1", "", e.cat, e.action, "alice", false)
	}
	spans := map[string]time.Duration{
		"1h": time.Hour, "24h": 24 * time.Hour, "7d": 7 * 24 * time.Hour, "30d": 30 * 24 * time.Hour,
	}
	cases := []struct {
		name, rng          string
		wantMatched, wantT int
	}{
		{"1h", "1h", 1, 2},
		{"24h", "24h", 2, 4},
		{"7d", "7d", 3, 5},
		{"30d", "30d", 3, 5},
		{"all", "all", 4, 7},
		{"default 24h", "", 2, 4},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			body := `{"filter":{"category":"login","action":"LOGIN_FAILED"},"group_by":["principal"],"threshold":2,"window_seconds":60`
			if tc.rng != "" {
				body += `,"range":"` + tc.rng + `"`
			}
			body += "}"
			w := alarmReq(h, "POST", "/api/alarm-rules/preview", body)
			if w.Code != http.StatusOK {
				t.Fatalf("preview = %d %s", w.Code, w.Body)
			}
			p := decode[alarmPreviewJSON](t, w)
			if p.Matched != tc.wantMatched || p.Total != tc.wantT {
				t.Fatalf("matched/total = %d/%d, want %d/%d", p.Matched, p.Total, tc.wantMatched, tc.wantT)
			}
			if p.Threshold != 2 || p.WindowSeconds != 60 || len(p.GroupBy) != 1 || p.GroupBy[0] != "principal" {
				t.Fatalf("echoed rule fields = %+v", p)
			}
			if p.Groups == nil {
				t.Fatalf("groups must be an array, got null: %s", w.Body)
			}
			from, err := time.Parse(time.RFC3339, p.Range.From)
			if err != nil {
				t.Fatalf("range.from %q: %v", p.Range.From, err)
			}
			to, err := time.Parse(time.RFC3339, p.Range.To)
			if err != nil {
				t.Fatalf("range.to %q: %v", p.Range.To, err)
			}
			if tc.rng == "all" {
				if !from.Equal(events[6].at) {
					t.Fatalf("all range from = %v, want earliest %v", from, events[6].at)
				}
			} else {
				wantSpan := spans[tc.rng]
				if tc.rng == "" {
					wantSpan = 24 * time.Hour
				}
				if to.Sub(from) != wantSpan {
					t.Fatalf("range span = %v, want %v", to.Sub(from), wantSpan)
				}
			}
			wantSample := min(tc.wantMatched, 5)
			if len(p.Sample) != wantSample {
				t.Fatalf("sample = %d events, want %d", len(p.Sample), wantSample)
			}
			for _, ev := range p.Sample {
				var action string
				if err := json.Unmarshal(ev["action"], &action); err != nil || action != "LOGIN_FAILED" {
					t.Fatalf("sample contains non-matching event: %s (%v)", ev["action"], err)
				}
			}
		})
	}
}

func TestAlarmPreviewSampleLimitAndEventShape(t *testing.T) {
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	var seq uint64
	for i := 0; i < 7; i++ {
		seq++
		seedPreviewAPIEvent(t, st, fmt.Sprintf("m%d", i), seq, now.Add(-time.Duration(i+2)*time.Second),
			"i1", "db1", "login", "LOGIN_FAILED", "alice", false)
	}
	seq++
	seedPreviewAPIEvent(t, st, "other", seq, now.Add(-time.Second), "i1", "db1", "ddl", "CREATE_TABLE", "alice", true)
	body := `{"filter":{"category":"login","action":"LOGIN_FAILED","success":false,"instance":"i1","database":"db1"},"group_by":["principal"],"threshold":1,"window_seconds":600,"range":"24h"}`
	w := alarmReq(h, "POST", "/api/alarm-rules/preview", body)
	if w.Code != http.StatusOK {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	p := decode[alarmPreviewJSON](t, w)
	if p.Matched != 7 || p.Total != 8 || len(p.Sample) != 5 {
		t.Fatalf("matched/total/sample = %d/%d/%d, want 7/8/5", p.Matched, p.Total, len(p.Sample))
	}
	for _, ev := range p.Sample {
		var id string
		_ = json.Unmarshal(ev["id"], &id)
		if id == "other" {
			t.Fatalf("sample contains non-matching event: %s", w.Body)
		}
	}
	// Sample items share the /api/events item JSON shape.
	eventsResp := alarmReq(h, "GET", "/api/events?limit=1", "")
	if eventsResp.Code != http.StatusOK {
		t.Fatalf("events = %d %s", eventsResp.Code, eventsResp.Body)
	}
	var page struct {
		Items []map[string]json.RawMessage `json:"items"`
	}
	if err := json.Unmarshal(eventsResp.Body.Bytes(), &page); err != nil || len(page.Items) != 1 {
		t.Fatalf("events page = %s (%v)", eventsResp.Body, err)
	}
	if len(p.Sample[0]) != len(page.Items[0]) {
		t.Fatalf("sample keys = %d, events keys = %d", len(p.Sample[0]), len(page.Items[0]))
	}
	for k := range page.Items[0] {
		if _, ok := p.Sample[0][k]; !ok {
			t.Fatalf("sample missing event field %q", k)
		}
	}
}

func TestAlarmPreviewGroupsBreachingOrderingAndLimit(t *testing.T) {
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	var seq uint64
	add := func(princ string, n int, base time.Time) {
		for i := 0; i < n; i++ {
			seq++
			seedPreviewAPIEvent(t, st, fmt.Sprintf("g%d", seq), seq, base.Add(time.Duration(i)*time.Second),
				"i1", "", "login", "LOGIN_FAILED", princ, false)
		}
	}
	aliceBase := now.Add(-120 * time.Second)
	add("alice", 5, aliceBase)
	add("bob", 3, now.Add(-110*time.Second))
	add("carol", 3, now.Add(-105*time.Second))
	add("dave", 2, now.Add(-100*time.Second))
	add("alice", 4, now.Add(-30*time.Minute))
	body := `{"filter":{"category":"login","action":"LOGIN_FAILED"},"group_by":["principal","instance_id"],"threshold":3,"window_seconds":600,"range":"24h"}`
	w := alarmReq(h, "POST", "/api/alarm-rules/preview", body)
	if w.Code != http.StatusOK {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	p := decode[alarmPreviewJSON](t, w)
	if p.Matched != 17 || p.Total != 17 {
		t.Fatalf("matched/total = %d/%d, want 17/17", p.Matched, p.Total)
	}
	wantKeys := []string{
		`{"principal":"alice","instance_id":"i1"}`,
		`{"principal":"bob","instance_id":"i1"}`,
		`{"principal":"carol","instance_id":"i1"}`,
		`{"principal":"dave","instance_id":"i1"}`,
	}
	wantCounts := []int{5, 3, 3, 2}
	wantBreach := []bool{true, true, true, false}
	if len(p.Groups) != len(wantKeys) {
		t.Fatalf("groups = %+v, want %d", p.Groups, len(wantKeys))
	}
	for i, g := range p.Groups {
		if string(g.Key) != wantKeys[i] || g.Count != wantCounts[i] || g.Breaching != wantBreach[i] {
			t.Fatalf("group %d = %+v, want key %s count %d breaching %v", i, g, wantKeys[i], wantCounts[i], wantBreach[i])
		}
	}
	aliceLast, err := time.Parse(time.RFC3339, p.Groups[0].LastAt)
	if err != nil || !aliceLast.Equal(aliceBase.Add(4*time.Second)) {
		t.Fatalf("alice last_at = %q (%v), want %v", p.Groups[0].LastAt, err, aliceBase.Add(4*time.Second))
	}
	if p.BreachingGroups != 3 {
		t.Fatalf("breaching_groups = %d, want 3", p.BreachingGroups)
	}

	// More than 50 breaching groups: response groups cap at 50, breaching_groups counts all.
	h2, st2 := newTestHandler(t)
	for i := 0; i < 60; i++ {
		seedPreviewAPIEvent(t, st2, fmt.Sprintf("b%d", i), uint64(i+1), now.Add(-time.Duration(i+1)*time.Second),
			"i1", "", "login", "LOGIN_FAILED", fmt.Sprintf("p%02d", i), false)
	}
	body2 := `{"filter":{"category":"login","action":"LOGIN_FAILED"},"group_by":["principal"],"threshold":1,"window_seconds":600,"range":"24h"}`
	w2 := alarmReq(h2, "POST", "/api/alarm-rules/preview", body2)
	if w2.Code != http.StatusOK {
		t.Fatalf("preview many = %d %s", w2.Code, w2.Body)
	}
	p2 := decode[alarmPreviewJSON](t, w2)
	if len(p2.Groups) != 50 || p2.BreachingGroups != 60 {
		t.Fatalf("groups = %d breaching_groups = %d, want 50 and 60", len(p2.Groups), p2.BreachingGroups)
	}
	if string(p2.Groups[0].Key) != `{"principal":"p00"}` || string(p2.Groups[49].Key) != `{"principal":"p49"}` {
		t.Fatalf("group keys = first %s last %s", p2.Groups[0].Key, p2.Groups[49].Key)
	}
	for _, g := range p2.Groups {
		if !g.Breaching || g.Count != 1 {
			t.Fatalf("group = %+v", g)
		}
	}
}

func TestAlarmPreviewRejections(t *testing.T) {
	valid := `{"filter":{"category":"login","success":false},"group_by":["principal"],"threshold":2,"window_seconds":60,"range":"24h"}`
	tests := []struct {
		name, ctype, body string
		want              int
	}{
		{"bad json", "application/json", "{", 400},
		{"unknown field", "application/json", `{"filter":{},"group_by":["principal"],"threshold":2,"window_seconds":60,"bogus":1}`, 400},
		{"unknown filter field", "application/json", `{"filter":{"x":1},"group_by":["principal"],"threshold":2,"window_seconds":60}`, 400},
		{"bad group_by", "application/json", strings.Replace(valid, `"principal"`, `"category"`, 1), 400},
		{"empty group_by", "application/json", strings.Replace(valid, `["principal"]`, `[]`, 1), 400},
		{"zero threshold", "application/json", strings.Replace(valid, `"threshold":2`, `"threshold":0`, 1), 400},
		{"negative threshold", "application/json", strings.Replace(valid, `"threshold":2`, `"threshold":-1`, 1), 400},
		{"zero window", "application/json", strings.Replace(valid, `"window_seconds":60`, `"window_seconds":0`, 1), 400},
		{"negative window", "application/json", strings.Replace(valid, `"window_seconds":60`, `"window_seconds":-5`, 1), 400},
		{"bad range", "application/json", strings.Replace(valid, `"range":"24h"`, `"range":"2h"`, 1), 400},
		{"bad success", "application/json", strings.Replace(valid, `"success":false`, `"success":"yes"`, 1), 400},
		{"bad category", "application/json", strings.Replace(valid, `"category":"login"`, `"category":"bogus"`, 1), 400},
		{"too large", "application/json", strings.Replace(valid, `"range":"24h"`, `"range":"`+strings.Repeat("a", 70<<10)+`"`, 1), 413},
		{"wrong content type", "text/plain", valid, 415},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			h, _ := newTestHandler(t)
			r := httptest.NewRequest("POST", "/api/alarm-rules/preview", strings.NewReader(tt.body))
			r.Host = "127.0.0.1:8080"
			r.Header.Set("Content-Type", tt.ctype)
			r.Header.Set("Authorization", "Bearer "+testAdminToken)
			w := httptest.NewRecorder()
			h.ServeHTTP(w, r)
			if w.Code != tt.want {
				t.Fatalf("status = %d, want %d: %s", w.Code, tt.want, w.Body)
			}
			if l := alarmReq(h, "GET", "/api/alarm-rules", ""); strings.TrimSpace(l.Body.String()) != "[]" {
				t.Fatalf("rejected input stored a rule: %s", l.Body)
			}
		})
	}
}

func TestAlarmPreviewRoutesAndErrors(t *testing.T) {
	h, _ := newTestHandler(t)
	previewBody := `{"filter":{},"group_by":["principal"],"threshold":1,"window_seconds":60,"range":"24h"}`
	if w := alarmReq(h, "POST", "/api/alarm-rules/preview", previewBody); w.Code != http.StatusOK {
		t.Fatalf("POST preview = %d %s", w.Code, w.Body)
	}
	if w := alarmReq(h, "GET", "/api/alarm-rules/preview", ""); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("GET preview collection = %d, want 405", w.Code)
	}
	if w := alarmReq(h, "GET", "/api/alarm-rules/nope/preview", ""); w.Code != http.StatusNotFound {
		t.Fatalf("unknown rule preview = %d, want 404", w.Code)
	}
	create := alarmReq(h, "POST", "/api/alarm-rules", s5Rule)
	if create.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", create.Code, create.Body)
	}
	id := decode[struct {
		ID string `json:"id"`
	}](t, create).ID
	if w := alarmReq(h, "GET", "/api/alarm-rules/"+id+"/preview?range=2h", ""); w.Code != http.StatusBadRequest {
		t.Fatalf("saved preview bad range = %d, want 400: %s", w.Code, w.Body)
	}
	if w := alarmReq(h, "POST", "/api/alarm-rules/"+id+"/preview", "{}"); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("POST saved preview = %d, want 405", w.Code)
	}
	if w := alarmReq(h, "POST", "/api/alarm-rules/preview", strings.Replace(previewBody, `"24h"`, `"2h"`, 1)); w.Code != http.StatusBadRequest {
		t.Fatalf("POST preview bad range = %d, want 400: %s", w.Code, w.Body)
	}
}

func normalizeAlarmPreview(t *testing.T, p alarmPreviewJSON) string {
	t.Helper()
	p.Range.From, p.Range.To = "", ""
	b, err := json.Marshal(p)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func TestAlarmSavedRulePreviewMatchesPOSTPreview(t *testing.T) {
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	seedPreviewAPIEvent(t, st, "a1", 1, now.Add(-5*time.Minute), "i1", "", "login", "LOGIN_FAILED", "alice", false)
	seedPreviewAPIEvent(t, st, "a2", 2, now.Add(-4*time.Minute), "i1", "", "login", "LOGIN_FAILED", "alice", false)
	seedPreviewAPIEvent(t, st, "b1", 3, now.Add(-6*time.Minute), "i1", "", "login", "LOGIN_FAILED", "bob", false)
	seedPreviewAPIEvent(t, st, "o1", 4, now.Add(-1*time.Minute), "i1", "", "ddl", "CREATE_TABLE", "alice", true)
	createBody := `{"name":"saved","filter":{"category":"login","action":"LOGIN_FAILED"},"group_by":["principal","instance_id"],"threshold":2,"window_seconds":600,"notify_channel":"log"}`
	w := alarmReq(h, "POST", "/api/alarm-rules", createBody)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	id := decode[struct {
		ID string `json:"id"`
	}](t, w).ID
	baseBody := `{"filter":{"category":"login","action":"LOGIN_FAILED"},"group_by":["principal","instance_id"],"threshold":2,"window_seconds":600`
	for _, tc := range []struct {
		name, postRange, getTarget string
		wantSpan                   time.Duration
	}{
		{"explicit 1h", `,"range":"1h"`, "/api/alarm-rules/" + id + "/preview?range=1h", time.Hour},
		{"default 24h", "", "/api/alarm-rules/" + id + "/preview", 24 * time.Hour},
	} {
		t.Run(tc.name, func(t *testing.T) {
			pw := alarmReq(h, "POST", "/api/alarm-rules/preview", baseBody+tc.postRange+"}")
			if pw.Code != http.StatusOK {
				t.Fatalf("POST preview = %d %s", pw.Code, pw.Body)
			}
			gw := alarmReq(h, "GET", tc.getTarget, "")
			if gw.Code != http.StatusOK {
				t.Fatalf("GET saved preview = %d %s", gw.Code, gw.Body)
			}
			post := decode[alarmPreviewJSON](t, pw)
			get := decode[alarmPreviewJSON](t, gw)
			if normalizeAlarmPreview(t, post) != normalizeAlarmPreview(t, get) {
				t.Fatalf("saved preview differs from POST preview\nPOST: %s\nGET:  %s", pw.Body, gw.Body)
			}
			if post.Matched != 3 || post.Total != 4 || post.BreachingGroups != 1 || len(post.Groups) != 2 {
				t.Fatalf("preview = %+v", post)
			}
			from, _ := time.Parse(time.RFC3339, post.Range.From)
			to, _ := time.Parse(time.RFC3339, post.Range.To)
			if to.Sub(from) != tc.wantSpan {
				t.Fatalf("range span = %v, want %v", to.Sub(from), tc.wantSpan)
			}
		})
	}
}

func TestIncidentsFilterByRuleAndStatusAll(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	r1, err := st.CreateRule(ctx, store.AlarmRule{Name: "rule one", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	r2, err := st.CreateRule(ctx, store.AlarmRule{Name: "rule two", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	open1, err := st.OpenIncident(ctx, r1.ID, `{"principal":"a"}`, 1, now, now)
	if err != nil {
		t.Fatal(err)
	}
	ack1, err := st.OpenIncident(ctx, r1.ID, `{"principal":"b"}`, 2, now.Add(-time.Minute), now)
	if err != nil {
		t.Fatal(err)
	}
	if err := st.AckIncident(ctx, ack1.ID); err != nil {
		t.Fatal(err)
	}
	res1, err := st.OpenIncident(ctx, r1.ID, `{"principal":"c"}`, 3, now.Add(-2*time.Minute), now)
	if err != nil {
		t.Fatal(err)
	}
	if err := st.ResolveIncident(ctx, res1.ID, now); err != nil {
		t.Fatal(err)
	}
	open2, err := st.OpenIncident(ctx, r2.ID, `{"principal":"d"}`, 4, now, now)
	if err != nil {
		t.Fatal(err)
	}
	setOf := func(target string) map[string]string {
		t.Helper()
		w := alarmReq(h, "GET", target, "")
		if w.Code != http.StatusOK {
			t.Fatalf("GET %s = %d %s", target, w.Code, w.Body)
		}
		list := decode[[]incidentJSON](t, w)
		out := make(map[string]string, len(list))
		for _, inc := range list {
			out[inc.ID] = inc.Status
		}
		return out
	}
	all := setOf("/api/incidents?status=all")
	if len(all) != 4 || all[open1.ID] != "open" || all[ack1.ID] != "ack" || all[res1.ID] != "resolved" || all[open2.ID] != "open" {
		t.Fatalf("status=all incidents = %v", all)
	}
	def := setOf("/api/incidents")
	if len(def) != 3 || def[res1.ID] != "" || def[open1.ID] != "open" || def[ack1.ID] != "ack" || def[open2.ID] != "open" {
		t.Fatalf("default incidents = %v", def)
	}
	byRule := setOf("/api/incidents?rule_id=" + r1.ID)
	if len(byRule) != 2 || byRule[open1.ID] != "open" || byRule[ack1.ID] != "ack" {
		t.Fatalf("rule_id filtered incidents = %v", byRule)
	}
	byRuleAll := setOf("/api/incidents?rule_id=" + r1.ID + "&status=all")
	if len(byRuleAll) != 3 || byRuleAll[res1.ID] != "resolved" || byRuleAll[open1.ID] != "open" || byRuleAll[ack1.ID] != "ack" {
		t.Fatalf("rule_id+all incidents = %v", byRuleAll)
	}
	if w := alarmReq(h, "GET", "/api/incidents?rule_id="+r2.ID+"&status=resolved", ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("rule two resolved = %d %q", w.Code, w.Body)
	}
}

func TestEmailRuleRequiresSMTPConfig(t *testing.T) {
	h, _ := newTestHandler(t)
	w := alarmReq(h, "POST", "/api/alarm-rules", notifyRuleBody("email", "ops@example.com", ""))
	if w.Code != http.StatusBadRequest || !strings.Contains(strings.ToLower(w.Body.String()), "smtp") {
		t.Fatalf("email without SMTP = %d %s", w.Code, w.Body)
	}
	if l := alarmReq(h, "GET", "/api/alarm-rules", ""); strings.TrimSpace(l.Body.String()) != "[]" {
		t.Fatalf("rejected input stored a rule: %s", l.Body)
	}
}

type alarmRuleJSON struct {
	ID             string          `json:"id"`
	Name           string          `json:"name"`
	Filter         json.RawMessage `json:"filter"`
	GroupBy        []string        `json:"group_by"`
	Threshold      int             `json:"threshold"`
	WindowSeconds  int             `json:"window_seconds"`
	SilenceMinutes int             `json:"silence_minutes"`
	NotifyChannel  string          `json:"notify_channel"`
	NotifyTarget   string          `json:"notify_target"`
	Enabled        bool            `json:"enabled"`
	CreatedAt      string          `json:"created_at"`
}

func TestAlarmRuleUpdate(t *testing.T) {
	h, _ := newTestHandler(t, withChannelKey())
	w := alarmReq(h, "POST", "/api/alarm-rules", strings.TrimSuffix(s5Rule, "}")+`,"silence_minutes":15}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	created := decode[alarmRuleJSON](t, w)
	if created.ID == "" || created.CreatedAt == "" {
		t.Fatalf("created rule = %+v", created)
	}

	putBody := `{"name":"edited rule","filter":{"statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],"object":{"contains":"cli"},"success":false},` +
		`"group_by":["principal","database_name"],"threshold":9,"window_seconds":900,` +
		`"notify_channel":"webhook","notify_target":"https://hook.example/x","enabled":false}`
	w = alarmReq(h, "PUT", "/api/alarm-rules/"+created.ID, putBody)
	if w.Code != http.StatusOK {
		t.Fatalf("update = %d %s", w.Code, w.Body)
	}
	got := decode[alarmRuleJSON](t, w)
	if got.ID != created.ID || got.Name != "edited rule" || got.Threshold != 9 || got.WindowSeconds != 900 ||
		got.NotifyChannel != "webhook" || got.NotifyTarget != "" || got.Enabled ||
		strings.Join(got.GroupBy, ",") != "principal,database_name" {
		t.Fatalf("updated rule = %+v", got)
	}
	if got.CreatedAt != created.CreatedAt {
		t.Fatalf("created_at = %q, want preserved %q", got.CreatedAt, created.CreatedAt)
	}
	if got.SilenceMinutes != 15 {
		t.Fatalf("silence_minutes = %d, want preserved 15", got.SilenceMinutes)
	}
	var filter map[string]json.RawMessage
	if err := json.Unmarshal(got.Filter, &filter); err != nil {
		t.Fatalf("filter = %s: %v", got.Filter, err)
	}
	var conds []map[string]string
	if err := json.Unmarshal(filter["statement"], &conds); err != nil || len(conds) != 2 ||
		conds[0]["contains"] != "DELETE" || conds[1]["not_contains"] != "WHERE" {
		t.Fatalf("statement conditions = %s (%v)", filter["statement"], err)
	}
	if string(filter["success"]) != "false" {
		t.Fatalf("success = %s", filter["success"])
	}
	list := decode[[]alarmRuleJSON](t, alarmReq(h, "GET", "/api/alarm-rules", ""))
	if len(list) != 1 || list[0].Name != "edited rule" || list[0].CreatedAt != created.CreatedAt {
		t.Fatalf("list after update = %+v", list)
	}

	// enabled is optional in the body: without it the stored value is kept.
	if w := alarmReq(h, "PATCH", "/api/alarm-rules/"+created.ID, `{"enabled":true}`); w.Code != http.StatusOK {
		t.Fatalf("patch enabled = %d %s", w.Code, w.Body)
	}
	w = alarmReq(h, "PUT", "/api/alarm-rules/"+created.ID,
		`{"name":"edited rule","filter":{"statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],"object":{"contains":"cli"},"success":false},`+
			`"group_by":["principal","database_name"],"threshold":9,"window_seconds":900,`+
			`"notify_channel":"webhook","notify_target":"https://hook.example/x"}`)
	if w.Code != http.StatusOK || !decode[alarmRuleJSON](t, w).Enabled {
		t.Fatalf("update without enabled = %d %s, want enabled kept true", w.Code, w.Body)
	}

	if w := alarmReq(h, "PUT", "/api/alarm-rules/nope", putBody); w.Code != http.StatusNotFound {
		t.Fatalf("update unknown id = %d %s, want 404", w.Code, w.Body)
	}

	invalid := []struct {
		name, body string
	}{
		{"bad filter", `{"name":"x","filter":{"object":[]},"group_by":["principal"],"threshold":1,"window_seconds":60,"notify_channel":"log"}`},
		{"empty group_by", `{"name":"x","filter":{},"group_by":[],"threshold":1,"window_seconds":60,"notify_channel":"log"}`},
		{"bad notify", `{"name":"x","filter":{},"group_by":["principal"],"threshold":1,"window_seconds":60,"notify_channel":"sms"}`},
		{"email without smtp", `{"name":"x","filter":{},"group_by":["principal"],"threshold":1,"window_seconds":60,"notify_channel":"email","notify_target":"ops@example.com"}`},
		{"empty name", `{"name":" ","filter":{},"group_by":["principal"],"threshold":1,"window_seconds":60,"notify_channel":"log"}`},
		{"zero threshold", `{"name":"x","filter":{},"group_by":["principal"],"threshold":0,"window_seconds":60,"notify_channel":"log"}`},
		{"negative silence", `{"name":"x","filter":{},"group_by":["principal"],"threshold":1,"window_seconds":60,"notify_channel":"log","silence_minutes":-1}`},
		{"unknown field", `{"name":"x","filter":{},"group_by":["principal"],"threshold":1,"window_seconds":60,"notify_channel":"log","bogus":1}`},
		{"bad json", `{`},
	}
	for _, tc := range invalid {
		t.Run(tc.name, func(t *testing.T) {
			w := alarmReq(h, "PUT", "/api/alarm-rules/"+created.ID, tc.body)
			if w.Code != http.StatusBadRequest {
				t.Fatalf("status = %d, want 400: %s", w.Code, w.Body)
			}
			list := decode[[]alarmRuleJSON](t, alarmReq(h, "GET", "/api/alarm-rules", ""))
			if len(list) != 1 || list[0].Name != "edited rule" || list[0].Threshold != 9 {
				t.Fatalf("rejected update changed the rule: %+v", list)
			}
		})
	}

	if w := alarmReq(h, "PATCH", "/api/alarm-rules/"+created.ID, `{"silence_minutes":5}`); w.Code != http.StatusOK ||
		decode[alarmRuleJSON](t, w).SilenceMinutes != 5 {
		t.Fatalf("patch after update = %d %s", w.Code, w.Body)
	}
	if w := alarmReq(h, "DELETE", "/api/alarm-rules/"+created.ID, ""); w.Code != http.StatusNoContent {
		t.Fatalf("delete after update = %d %s", w.Code, w.Body)
	}
}

// withChannelKey gives a handler the master key that sealing channel URLs needs.
func withChannelKey() api.Option {
	return api.WithSMTPSettings(rules.NewSMTPSettings(rules.SMTPConfig{}), channelMasterKey)
}
