package api_test

import (
	"context"
	"encoding/json"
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
		{"bad group_by", "application/json", strings.Replace(ok(""), `"principal"`, `"object_name"`, 1), 400},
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
	h, _ := newTestHandler(t)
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
	eng := rules.NewEngine(st, map[string]rules.Notifier{"log": rules.LogNotifier{Logger: slog.New(slog.NewTextHandler(io.Discard, nil))}})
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
	}
	for _, tt := range rejections {
		t.Run(tt.name, func(t *testing.T) {
			h, _ := newTestHandlerWithOptions(t, api.WithSMTPHost("smtp.example.com"))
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
		{"slack local http url", "slack", "http://127.0.0.1:8080/hook"},
	}
	for _, tt := range valid {
		t.Run(tt.name, func(t *testing.T) {
			h, _ := newTestHandlerWithOptions(t, api.WithSMTPHost("smtp.example.com"))
			w := alarmReq(h, "POST", "/api/alarm-rules", notifyRuleBody(tt.channel, tt.target, ""))
			if w.Code != http.StatusCreated {
				t.Fatalf("status = %d, want 201: %s", w.Code, w.Body)
			}
			got := decode[struct {
				NotifyChannel string `json:"notify_channel"`
				NotifyTarget  string `json:"notify_target"`
			}](t, w)
			if got.NotifyChannel != tt.channel || got.NotifyTarget != tt.target {
				t.Fatalf("response = %+v", got)
			}
		})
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
