package api_test

import (
	"context"
	"encoding/json"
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

func baselineHandler(t *testing.T, st *store.Store) http.Handler {
	t.Helper()
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return withToken(api.NewHandler(st, log, testAdminToken))
}

func mustJSON(t *testing.T, v any) string {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func TestBaselineEndpointsRequireViewerAndValidate(t *testing.T) {
	h, _ := newTestHandler(t)
	raw := api.NewHandler(mustStore(t), slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)
	for _, path := range []string{"/api/baseline", "/api/baseline/changes"} {
		r := httptest.NewRequest("GET", path, nil)
		r.Host = "127.0.0.1:8080"
		w := httptest.NewRecorder()
		raw.ServeHTTP(w, r)
		if w.Code != http.StatusUnauthorized {
			t.Errorf("%s without token = %d, want 401", path, w.Code)
		}
	}
	for _, tc := range []struct {
		path string
		code int
		msg  string
	}{
		{"/api/baseline?section=nope", 400, "section"},
		{"/api/baseline/changes?range=2y", 400, "range must be"},
		{"/api/baseline/changes?range=1h", 200, ""},
		{"/api/baseline", 200, ""},
	} {
		w := alarmReq(h, "GET", tc.path, "")
		if w.Code != tc.code || (tc.msg != "" && !strings.Contains(w.Body.String(), tc.msg)) {
			t.Errorf("GET %s = %d %s, want %d %q", tc.path, w.Code, w.Body, tc.code, tc.msg)
		}
	}
}

func TestIncidentDetailAlwaysHasChangesArray(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "r", Filter: store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 300, NotifyChannel: "log", Enabled: true}, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, `{"principal":"x"}`, 1, triageT0, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	w := alarmReq(h, "GET", "/api/incidents/"+inc.ID, "")
	if w.Code != 200 {
		t.Fatalf("detail = %d %s", w.Code, w.Body)
	}
	got := decode[struct {
		Changes []json.RawMessage `json:"changes"`
	}](t, w)
	if got.Changes == nil || len(got.Changes) != 0 || !strings.Contains(w.Body.String(), `"changes":[]`) {
		t.Fatalf("changes = %s, want empty array in %s", w.Body, w.Body)
	}
}

func TestBaselineTemplateCoverageGap(t *testing.T) {
	st := mustStore(t)
	ctx := context.Background()
	for _, id := range []string{"a", "b"} {
		if err := st.CreateInstance(ctx, store.InstanceRecord{ID: id, Name: id, Engine: "sql_server", Categories: "permission"}); err != nil {
			t.Fatal(err)
		}
	}
	h := baselineHandler(t, st)
	list := listTemplates(t, h)
	tpl, ok := list["baseline"]
	if !ok {
		t.Fatal("baseline template not listed")
	}
	if len(tpl.CoverageGaps) != 2 || tpl.CoverageGaps[0].InstanceID != "a" || tpl.CoverageGaps[1].InstanceID != "b" {
		t.Fatalf("baseline gaps = %+v", tpl.CoverageGaps)
	}
	if !strings.Contains(mustJSON(t, tpl), "sin línea base") {
		t.Fatalf("baseline gap lacks 'sin línea base': %s", mustJSON(t, tpl))
	}
	for _, key := range []string{"trustworthy", "clr", "ownership", "serverrole"} {
		if _, ok := list[key]; !ok {
			t.Errorf("template %s missing", key)
		}
	}
}

func TestBaselineChangesRollbackAndIncidentChanges(t *testing.T) {
	ctx := context.Background()
	st := mustStore(t)
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := withToken(api.NewHandler(st, log, testAdminToken, api.WithClock(func() time.Time { return now })))
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i1", Name: "i1", Engine: "sql_server", Categories: "permission"}); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ReplaceBaseline(ctx, "i1", []store.BaselineItem{
		{Section: "server_config", Key: "xp_cmdshell", Value: `{"value":0,"is_advanced":true}`},
	}, now.Add(-2*time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ReplaceBaseline(ctx, "i1", []store.BaselineItem{
		{Section: "server_config", Key: "xp_cmdshell", Value: `{"value":1,"is_advanced":true}`},
	}, now.Add(-time.Minute)); err != nil {
		t.Fatal(err)
	}

	w := alarmReq(h, "GET", "/api/baseline?instance_id=i1&section=server_config", "")
	if w.Code != 200 {
		t.Fatalf("items = %d %s", w.Code, w.Body)
	}
	items := decode[[]struct {
		Section string `json:"section"`
		Key     string `json:"key"`
		Value   string `json:"value"`
	}](t, w)
	if len(items) != 1 || items[0].Key != "xp_cmdshell" || !strings.Contains(items[0].Value, `"value":1`) {
		t.Fatalf("items = %+v", items)
	}
	w = alarmReq(h, "GET", "/api/baseline/changes?instance_id=i1&range=1h", "")
	if w.Code != 200 {
		t.Fatalf("changes = %d %s", w.Code, w.Body)
	}
	changes := decode[[]struct {
		ID           int64   `json:"id"`
		InstanceID   string  `json:"instance_id"`
		Section      string  `json:"section"`
		Key          string  `json:"key"`
		Before       *string `json:"before"`
		After        *string `json:"after"`
		Rollback     *string `json:"rollback"`
		DetectedAt   string  `json:"detected_at"`
		DatabaseName string  `json:"database_name"`
	}](t, w)
	if len(changes) != 1 || changes[0].ID == 0 || changes[0].InstanceID != "i1" || changes[0].Section != "server_config" ||
		changes[0].Key != "xp_cmdshell" || changes[0].DetectedAt == "" || changes[0].Before == nil || changes[0].After == nil {
		t.Fatalf("changes = %+v", changes)
	}
	if changes[0].Rollback == nil || !strings.Contains(*changes[0].Rollback, "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;") ||
		!strings.Contains(*changes[0].Rollback, "show advanced options") {
		t.Fatalf("rollback = %v", changes[0].Rollback)
	}
	w = alarmReq(h, "POST", "/api/alarm-templates/baseline/activate", `{}`)
	if w.Code != 201 {
		t.Fatalf("activate = %d %s", w.Code, w.Body)
	}
	w = alarmReq(h, "POST", "/api/alarm-templates/baseline/preview", `{"range":"all"}`)
	if preview := decode[struct {
		Matched int64 `json:"matched"`
	}](t, w); w.Code != 200 || preview.Matched != 1 {
		t.Fatalf("preview = %d %s", w.Code, w.Body)
	}
	if err := rules.NewEngine(st, nil).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	incs, err := st.ListIncidents(ctx, "")
	if err != nil || len(incs) != 1 {
		t.Fatalf("incidents = %+v, %v", incs, err)
	}
	w = alarmReq(h, "GET", "/api/incidents/"+incs[0].ID, "")
	if w.Code != 200 {
		t.Fatalf("detail = %d %s", w.Code, w.Body)
	}
	detail := decode[struct {
		EventCount int `json:"event_count"`
		Changes    []struct {
			ID       int64   `json:"id"`
			Section  string  `json:"section"`
			Key      string  `json:"key"`
			Before   *string `json:"before"`
			After    *string `json:"after"`
			Rollback *string `json:"rollback"`
		} `json:"changes"`
	}](t, w)
	if detail.EventCount != 1 || len(detail.Changes) != 1 || detail.Changes[0].Rollback == nil ||
		!strings.Contains(*detail.Changes[0].Rollback, "sp_configure") {
		t.Fatalf("detail = %+v", detail)
	}
}
