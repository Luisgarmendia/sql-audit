package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

func exReq(h http.Handler, method, target, body string) *httptest.ResponseRecorder {
	return doAuth(h, method, target, body, "Bearer "+testAdminToken)
}

func exDecode[T any](t *testing.T, w *httptest.ResponseRecorder) T {
	t.Helper()
	var v T
	if err := json.Unmarshal(w.Body.Bytes(), &v); err != nil {
		t.Fatalf("decode %q: %v", w.Body, err)
	}
	return v
}

func exAddInstance(t *testing.T, st *store.Store, id string) {
	t.Helper()
	if err := st.CreateInstance(context.Background(), store.InstanceRecord{ID: id, Name: id, Engine: "sqlserver", Host: "h", Port: 1433}); err != nil {
		t.Fatal(err)
	}
}

func exAddEvent(t *testing.T, st *store.Store, n int, inst, principal string) {
	t.Helper()
	now := time.Now().UTC()
	if err := st.Insert(context.Background(), store.Event{
		ID: fmt.Sprintf("e%d", n), OccurredAt: now.Add(-time.Minute), ReceivedAt: now, InstanceID: inst,
		Engine: "sqlserver", Category: "dml", Action: "SELECT", Principal: principal, Success: true,
		Severity: "info", SessionID: "s", SequenceNo: uint64(n), Raw: "{}",
	}); err != nil {
		t.Fatal(err)
	}
}

func TestExclusionsRequireAuthAndHost(t *testing.T) {
	// raw handler: newTestHandler would inject the token
	h := api.NewHandler(mustStore(t), slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)
	routes := [][2]string{
		{"GET", "/api/exclusions"}, {"POST", "/api/exclusions"}, {"PATCH", "/api/exclusions/x"},
		{"DELETE", "/api/exclusions/x"}, {"POST", "/api/exclusions/preview"}, {"GET", "/api/exclusions/suggestions"},
	}
	for _, rt := range routes {
		for _, authz := range []string{"", "Bearer wrong-token"} {
			if w := doAuth(h, rt[0], rt[1], "", authz); w.Code != http.StatusUnauthorized {
				t.Errorf("%s %s authz=%q = %d, want 401", rt[0], rt[1], authz, w.Code)
			}
		}
	}
	r := httptest.NewRequest("GET", "/api/exclusions", nil)
	r.Host = "evil.example.com"
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusForbidden {
		t.Fatalf("bad host = %d, want 403", w.Code)
	}
}

func TestExclusionEmptyStoreKeepsArraysNonNull(t *testing.T) {
	h, _ := newTestHandler(t)
	if w := exReq(h, "GET", "/api/exclusions", ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("rules = %d %q, want []", w.Code, w.Body)
	}

	w := exReq(h, "POST", "/api/exclusions/preview", `{"field":"principal","pattern":"svc_*"}`)
	if w.Code != http.StatusOK {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	var preview map[string]json.RawMessage
	if err := json.Unmarshal(w.Body.Bytes(), &preview); err != nil {
		t.Fatalf("decode preview %s: %v", w.Body, err)
	}
	if string(preview["samples"]) != "[]" {
		t.Errorf("preview.samples = %s, want []", preview["samples"])
	}

	w = exReq(h, "GET", "/api/exclusions/suggestions", "")
	if w.Code != http.StatusOK {
		t.Fatalf("suggestions = %d %s", w.Code, w.Body)
	}
	var suggestions struct {
		Fields map[string]json.RawMessage `json:"fields"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &suggestions); err != nil {
		t.Fatalf("decode suggestions %s: %v", w.Body, err)
	}
	for _, field := range []string{"principal", "action", "application", "database", "client_host", "object"} {
		if got := string(suggestions.Fields[field]); got != "[]" {
			t.Errorf("suggestions.fields[%s] = %s, want []", field, got)
		}
	}
}

func TestExclusionCreateListPatchDelete(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	if w := exReq(h, "GET", "/api/exclusions", ""); w.Code != 200 || strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("empty list = %d %q", w.Code, w.Body)
	}

	w := exReq(h, "POST", "/api/exclusions", `{"scope":"global","field":"principal","pattern":"svc_*","note":"noise"}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("create global = %d %s", w.Code, w.Body)
	}
	raw := exDecode[map[string]any](t, w)
	for _, k := range []string{"id", "scope", "instance_id", "field", "pattern", "enabled", "note", "created_at", "updated_at"} {
		if _, ok := raw[k]; !ok {
			t.Errorf("response missing %q: %v", k, raw)
		}
	}
	if raw["instance_id"] != nil || raw["enabled"] != true || raw["note"] != "noise" || raw["scope"] != "global" {
		t.Fatalf("created = %v", raw)
	}
	gid := raw["id"].(string)

	w = exReq(h, "POST", "/api/exclusions", `{"scope":"instance","instance_id":"i1","field":"database","pattern":"tempdb","enabled":false}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("create instance = %d %s", w.Code, w.Body)
	}
	inst := exDecode[map[string]any](t, w)
	if inst["instance_id"] != "i1" || inst["enabled"] != false {
		t.Fatalf("instance rule = %v", inst)
	}
	exAddInstance(t, st, "i2")
	if w := exReq(h, "POST", "/api/exclusions", `{"scope":"instance","instance_id":"i2","field":"action","pattern":"x"}`); w.Code != 201 {
		t.Fatal(w.Body)
	}

	list := exDecode[[]map[string]any](t, exReq(h, "GET", "/api/exclusions", ""))
	if len(list) != 3 {
		t.Fatalf("list all = %d", len(list))
	}
	list = exDecode[[]map[string]any](t, exReq(h, "GET", "/api/exclusions?instance=i1", ""))
	if len(list) != 2 || list[0]["id"] != gid || list[1]["instance_id"] != "i1" {
		t.Fatalf("list i1 = %v", list)
	}

	w = exReq(h, "PATCH", "/api/exclusions/"+gid, `{"pattern":"svc_?","enabled":false,"note":"n2"}`)
	if w.Code != 200 {
		t.Fatalf("patch = %d %s", w.Code, w.Body)
	}
	p := exDecode[map[string]any](t, w)
	if p["pattern"] != "svc_?" || p["enabled"] != false || p["note"] != "n2" || p["field"] != "principal" || p["id"] != gid {
		t.Fatalf("patched = %v", p)
	}

	if w := exReq(h, "DELETE", "/api/exclusions/"+gid, ""); w.Code != http.StatusNoContent || w.Body.Len() != 0 {
		t.Fatalf("delete = %d %q", w.Code, w.Body)
	}
	if w := exReq(h, "DELETE", "/api/exclusions/"+gid, ""); w.Code != http.StatusNotFound {
		t.Fatalf("delete again = %d", w.Code)
	}
	if w := exReq(h, "PATCH", "/api/exclusions/"+gid, `{"note":"x"}`); w.Code != http.StatusNotFound {
		t.Fatalf("patch deleted = %d", w.Code)
	}
}

func TestExclusionCreateRejections(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	long := strings.Repeat("a", 257)
	tests := []struct {
		name, body string
		want       int
	}{
		{"bad scope", `{"scope":"team","field":"principal","pattern":"x"}`, 400},
		{"bad field", `{"scope":"global","field":"category","pattern":"x"}`, 400},
		{"instance scope without instance", `{"scope":"instance","field":"principal","pattern":"x"}`, 400},
		{"global with instance", `{"scope":"global","instance_id":"i1","field":"principal","pattern":"x"}`, 400},
		{"empty pattern", `{"scope":"global","field":"principal","pattern":""}`, 400},
		{"long pattern", `{"scope":"global","field":"principal","pattern":"` + long + `"}`, 400},
		{"control char", `{"scope":"global","field":"principal","pattern":"a\u0000b"}`, 400},
		{"unknown field in body", `{"scope":"global","field":"principal","pattern":"x","bogus":1}`, 400},
		{"invalid json", `{`, 400},
		{"unknown instance", `{"scope":"instance","instance_id":"nope","field":"principal","pattern":"x"}`, 404},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			w := exReq(h, "POST", "/api/exclusions", tc.body)
			if w.Code != tc.want {
				t.Fatalf("status = %d %s, want %d", w.Code, w.Body, tc.want)
			}
			if e := exDecode[map[string]string](t, w); e["error"] == "" {
				t.Fatalf("no error message: %s", w.Body)
			}
		})
	}
	r := httptest.NewRequest("POST", "/api/exclusions", strings.NewReader(`{}`))
	r.Host = "127.0.0.1:8080"
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	r.Header.Set("Content-Type", "text/plain")
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusUnsupportedMediaType {
		t.Fatalf("content type = %d", w.Code)
	}
	big := `{"scope":"global","field":"principal","pattern":"x","note":"` + strings.Repeat("n", 70<<10) + `"}`
	if w := exReq(h, "POST", "/api/exclusions", big); w.Code != http.StatusRequestEntityTooLarge {
		t.Fatalf("oversized = %d", w.Code)
	}
	list := exDecode[[]any](t, exReq(h, "GET", "/api/exclusions", ""))
	if len(list) != 0 {
		t.Fatalf("rejected requests stored %d rules", len(list))
	}
}

func TestExclusionPatchRejections(t *testing.T) {
	h, _ := newTestHandler(t)
	w := exReq(h, "POST", "/api/exclusions", `{"scope":"global","field":"principal","pattern":"keep"}`)
	id := exDecode[map[string]any](t, w)["id"].(string)
	for name, body := range map[string]string{
		"empty object":    `{}`,
		"empty pattern":   `{"pattern":""}`,
		"control char":    `{"pattern":"a\nb"}`,
		"unknown field":   `{"field":"action"}`,
		"scope immutable": `{"scope":"instance"}`,
	} {
		if w := exReq(h, "PATCH", "/api/exclusions/"+id, body); w.Code != http.StatusBadRequest {
			t.Errorf("%s = %d %s, want 400", name, w.Code, w.Body)
		}
	}
	list := exDecode[[]map[string]any](t, exReq(h, "GET", "/api/exclusions", ""))
	if len(list) != 1 || list[0]["pattern"] != "keep" || list[0]["enabled"] != true {
		t.Fatalf("rule changed by rejected patches: %v", list)
	}
	if w := exReq(h, "GET", "/api/exclusions/"+id, ""); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("GET by id = %d", w.Code)
	}
	if w := exReq(h, "PUT", "/api/exclusions", ""); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("PUT = %d", w.Code)
	}
}

func TestExclusionPreview(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	exAddInstance(t, st, "i2")
	exAddEvent(t, st, 1, "i1", "svc_a")
	exAddEvent(t, st, 2, "i1", "svc_a")
	exAddEvent(t, st, 3, "i1", "svc_b")
	exAddEvent(t, st, 4, "i1", "alice")
	exAddEvent(t, st, 5, "i2", "svc_c")

	type sample struct {
		Value string `json:"value"`
		Count int64  `json:"count"`
	}
	type preview struct {
		Matched int64    `json:"matched"`
		Total   int64    `json:"total"`
		Range   string   `json:"range"`
		Samples []sample `json:"samples"`
	}
	w := exReq(h, "POST", "/api/exclusions/preview", `{"field":"principal","pattern":"SVC_*"}`)
	if w.Code != 200 {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	p := exDecode[preview](t, w)
	if p.Matched != 4 || p.Total != 5 || p.Range != "24h" || len(p.Samples) != 3 || p.Samples[0] != (sample{"svc_a", 2}) {
		t.Fatalf("preview = %+v", p)
	}
	p = exDecode[preview](t, exReq(h, "POST", "/api/exclusions/preview", `{"field":"principal","pattern":"svc_*","instance_id":"i1","range":"7d"}`))
	if p.Matched != 3 || p.Total != 4 || p.Range != "7d" {
		t.Fatalf("scoped preview = %+v", p)
	}
	w = exReq(h, "POST", "/api/exclusions/preview", `{"field":"object","pattern":"zzz"}`)
	if w.Code != 200 || !strings.Contains(w.Body.String(), `"samples":[]`) {
		t.Fatalf("no-match preview = %d %s", w.Code, w.Body)
	}
	for name, body := range map[string]string{
		"bad field":   `{"field":"category","pattern":"x"}`,
		"bad pattern": `{"field":"principal","pattern":""}`,
		"bad range":   `{"field":"principal","pattern":"x","range":"1y"}`,
		"unknown key": `{"field":"principal","pattern":"x","x":1}`,
	} {
		if w := exReq(h, "POST", "/api/exclusions/preview", body); w.Code != http.StatusBadRequest {
			t.Errorf("%s = %d %s, want 400", name, w.Code, w.Body)
		}
	}
	if w := exReq(h, "GET", "/api/exclusions/preview", ""); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("GET preview = %d", w.Code)
	}
}

func TestExclusionSuggestions(t *testing.T) {
	h, st := newTestHandler(t)
	exAddInstance(t, st, "i1")
	exAddEvent(t, st, 1, "i1", "svc_a")
	exAddEvent(t, st, 2, "i1", "svc_a")
	exAddEvent(t, st, 3, "i1", "alice")
	if w := exReq(h, "POST", "/api/exclusions", `{"scope":"global","field":"principal","pattern":"svc_*"}`); w.Code != 201 {
		t.Fatal(w.Body)
	}

	type sugg struct {
		Value    string `json:"value"`
		Count    int64  `json:"count"`
		Excluded bool   `json:"excluded"`
	}
	type resp struct {
		Range  string            `json:"range"`
		Total  int64             `json:"total"`
		Fields map[string][]sugg `json:"fields"`
	}
	w := exReq(h, "GET", "/api/exclusions/suggestions?instance=i1&range=24h", "")
	if w.Code != 200 {
		t.Fatalf("suggestions = %d %s", w.Code, w.Body)
	}
	r := exDecode[resp](t, w)
	if r.Range != "24h" || r.Total != 3 {
		t.Fatalf("resp = %+v", r)
	}
	for _, f := range []string{"principal", "action", "database", "client_host", "application", "object"} {
		if r.Fields[f] == nil {
			t.Errorf("field %q missing or null in %s", f, w.Body)
		}
	}
	pr := r.Fields["principal"]
	if len(pr) != 2 || pr[0] != (sugg{"svc_a", 2, true}) || pr[1] != (sugg{"alice", 1, false}) {
		t.Fatalf("principal = %+v", pr)
	}
	if a := r.Fields["action"]; len(a) != 1 || a[0] != (sugg{"SELECT", 3, false}) {
		t.Fatalf("action = %+v", a)
	}

	if r := exDecode[resp](t, exReq(h, "GET", "/api/exclusions/suggestions", "")); r.Range != "24h" || r.Total != 3 {
		t.Fatalf("default = %+v", r)
	}
	if w := exReq(h, "GET", "/api/exclusions/suggestions?range=2h", ""); w.Code != http.StatusBadRequest {
		t.Fatalf("bad range = %d", w.Code)
	}
	if w := exReq(h, "POST", "/api/exclusions/suggestions", ""); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("POST suggestions = %d", w.Code)
	}
}

func TestExclusionServerSideFlag(t *testing.T) {
	h, _ := newTestHandler(t)
	for field, want := range map[string]bool{"principal": true, "database": true, "application": true, "object": true, "action": false, "client_host": false} {
		w := exReq(h, "POST", "/api/exclusions", `{"scope":"global","field":"`+field+`","pattern":"x"}`)
		if w.Code != http.StatusCreated {
			t.Fatalf("create %s = %d %s", field, w.Code, w.Body)
		}
		if got := exDecode[map[string]any](t, w)["server_side"]; got != want {
			t.Errorf("%s server_side = %v, want %v", field, got, want)
		}
	}
	for _, x := range exDecode[[]map[string]any](t, exReq(h, "GET", "/api/exclusions", "")) {
		if _, ok := x["server_side"].(bool); !ok {
			t.Errorf("list item lacks boolean server_side: %v", x)
		}
	}
}
