package api_test

import (
	"context"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/version"
)

func strPtr(s string) *string { return &s }

func newTestHandler(t *testing.T, opts ...api.Option) (http.Handler, *store.Store) {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return withToken(api.NewHandler(st, log, testAdminToken, opts...)), st
}

func newTestHandlerWithVersion(t *testing.T, v string) (http.Handler, *store.Store) {
	t.Helper()
	prev := version.Version
	version.Version = v
	t.Cleanup(func() { version.Version = prev })
	return newTestHandler(t, api.WithServedVersion(func(context.Context) string { return v }))
}

var (
	t0 = time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	t1 = time.Date(2026, 2, 1, 9, 1, 0, 0, time.UTC)
)

func seedStore(t *testing.T, st *store.Store) {
	t.Helper()
	ctx := context.Background()
	if err := st.UpsertAgent(ctx, "ag1", "i1", "1.2.3", t0); err != nil {
		t.Fatalf("upsert ag1: %v", err)
	}
	if err := st.UpsertAgent(ctx, "ag2", "i2", "1.0.0", t1); err != nil {
		t.Fatalf("upsert ag2: %v", err)
	}
	events := []store.Event{
		{
			ID: "e1", OccurredAt: t0.Add(time.Second), ReceivedAt: t0.Add(2 * time.Second),
			InstanceID: "i1", DatabaseName: strPtr("db1"), Engine: "sql_server", Category: "login",
			Action: "LOGIN_FAILED", Principal: "alice", ClientHost: strPtr("10.0.0.1"),
			Success: false, Severity: "high", SessionID: "s1", SequenceNo: 1, Raw: `{"n":1}`,
		},
		{
			ID: "e2", OccurredAt: t0.Add(2 * time.Second), ReceivedAt: t0.Add(3 * time.Second),
			InstanceID: "i1", DatabaseName: strPtr("db2"), Engine: "sql_server", Category: "ddl",
			Action: "CREATE_TABLE", Principal: "bob", ObjectName: strPtr("dbo.t"),
			Success: true, Severity: "info", SessionID: "s2", SequenceNo: 2, Raw: `{"n":2}`,
		},
		{
			ID: "e3", OccurredAt: t0.Add(3 * time.Second), ReceivedAt: t0.Add(4 * time.Second),
			InstanceID: "i1", DatabaseName: nil, Engine: "sql_server", Category: "login",
			Action: "LOGIN_SUCCESS", Principal: "alice", ClientHost: strPtr("10.0.0.2"),
			Success: true, Severity: "info", SessionID: "s3", SequenceNo: 3, Raw: `{"n":3}`,
		},
		{
			ID: "e4", OccurredAt: t0.Add(4 * time.Second), ReceivedAt: t0.Add(5 * time.Second),
			InstanceID: "i2", DatabaseName: strPtr("db1"), Engine: "sql_server", Category: "login",
			Action: "LOGIN_FAILED", Principal: "carol", ClientHost: strPtr("10.0.0.3"),
			Success: false, Severity: "high", SessionID: "s4", SequenceNo: 1, Raw: `{"n":4}`,
		},
	}
	for _, e := range events {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
}

func get(t *testing.T, h http.Handler, target string) *httptest.ResponseRecorder {
	t.Helper()
	req := httptest.NewRequest(http.MethodGet, target, nil)
	req.Host = "127.0.0.1:8080"
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

type eventsPage struct {
	Items  []map[string]any `json:"items"`
	Total  int              `json:"total"`
	Limit  int              `json:"limit"`
	Offset int              `json:"offset"`
}

func decodePage(t *testing.T, body []byte) eventsPage {
	t.Helper()
	var page eventsPage
	if err := json.Unmarshal(body, &page); err != nil {
		t.Fatalf("decode events page %s: %v", body, err)
	}
	return page
}

func decodeObjects(t *testing.T, body []byte) []map[string]any {
	t.Helper()
	var rows []map[string]any
	if err := json.Unmarshal(body, &rows); err != nil {
		t.Fatalf("decode objects %s: %v", body, err)
	}
	return rows
}

func eventIDs(events []map[string]any) []string {
	ids := make([]string, len(events))
	for i, e := range events {
		ids[i], _ = e["id"].(string)
	}
	return ids
}

func sameStrings(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

func decodeCounts(t *testing.T, v any) map[string]int64 {
	t.Helper()
	raw, ok := v.(map[string]any)
	if !ok {
		t.Fatalf("want object for category counts, got %#v", v)
	}
	out := make(map[string]int64, len(raw))
	for k, val := range raw {
		n, ok := val.(float64)
		if !ok {
			t.Fatalf("category count %q is not a number: %#v", k, val)
		}
		out[k] = int64(n)
	}
	return out
}

func equalCounts(a, b map[string]int64) bool {
	if len(a) != len(b) {
		return false
	}
	for k, v := range a {
		if b[k] != v {
			return false
		}
	}
	return true
}

func categoryCounts(events []map[string]any) map[string]int64 {
	out := map[string]int64{}
	for _, e := range events {
		c, _ := e["category"].(string)
		out[c]++
	}
	return out
}

func TestHostHeaderValidation(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	for _, host := range []string{"127.0.0.1:8080", "localhost:8080", "[::1]:8080"} {
		t.Run("allow "+host, func(t *testing.T) {
			req := httptest.NewRequest(http.MethodGet, "/api/events", nil)
			req.Host = host
			rec := httptest.NewRecorder()
			h.ServeHTTP(rec, req)
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			page := decodePage(t, rec.Body.Bytes())
			if len(page.Items) != 4 || page.Total != 4 {
				t.Fatalf("got %d items total %d, want 4/4", len(page.Items), page.Total)
			}
		})
	}
	rejected := []struct{ name, target, host string }{
		{"foreign hostname", "/api/events", "evil.example.com"},
		{"foreign hostname with port", "/api/events", "evil.example.com:8080"},
		{"non-loopback ip", "/api/events", "192.168.1.10:8080"},
		{"empty host", "/api/events", ""},
		{"static route foreign host", "/", "evil.example.com"},
	}
	for _, tt := range rejected {
		t.Run(tt.name, func(t *testing.T) {
			req := httptest.NewRequest(http.MethodGet, tt.target, nil)
			req.Host = tt.host
			rec := httptest.NewRecorder()
			h.ServeHTTP(rec, req)
			if rec.Code != http.StatusForbidden {
				t.Fatalf("status = %d, want 403; body %s", rec.Code, rec.Body.String())
			}
			if ct := rec.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
				t.Fatalf("content-type = %q", ct)
			}
			var body map[string]any
			if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
				t.Fatalf("decode error body: %v", err)
			}
			if msg, ok := body["error"].(string); !ok || msg == "" {
				t.Fatalf("want non-empty error field, got %s", rec.Body.String())
			}
			if len(body) != 1 || strings.Contains(rec.Body.String(), "alice") || strings.Contains(rec.Body.String(), "e1") {
				t.Fatalf("forbidden response leaked data: %s", rec.Body.String())
			}
		})
	}
}

func TestEventsEndpointFilters(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	tests := []struct {
		name       string
		query      url.Values
		want       []string
		wantTotal  int
		wantLimit  int
		wantOffset int
	}{
		{"no filters", nil, []string{"e4", "e3", "e2", "e1"}, 4, 50, 0},
		{"instance", url.Values{"instance": {"i1"}}, []string{"e3", "e2", "e1"}, 3, 50, 0},
		{"database", url.Values{"database": {"db1"}}, []string{"e4", "e1"}, 2, 50, 0},
		{"category", url.Values{"category": {"ddl"}}, []string{"e2"}, 1, 50, 0},
		{"instance+database", url.Values{"instance": {"i1"}, "database": {"db1"}}, []string{"e1"}, 1, 50, 0},
		{"instance+database+category", url.Values{"instance": {"i1"}, "database": {"db2"}, "category": {"ddl"}}, []string{"e2"}, 1, 50, 0},
		{"limit", url.Values{"limit": {"2"}}, []string{"e4", "e3"}, 4, 2, 0},
		{"limit with filter", url.Values{"instance": {"i1"}, "limit": {"1"}}, []string{"e3"}, 3, 1, 0},
		{"unknown instance", url.Values{"instance": {"nope"}}, []string{}, 0, 50, 0},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			target := "/api/events"
			if len(tt.query) > 0 {
				target += "?" + tt.query.Encode()
			}
			rec := get(t, h, target)
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			if ct := rec.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
				t.Fatalf("content-type = %q", ct)
			}
			page := decodePage(t, rec.Body.Bytes())
			if got := eventIDs(page.Items); !sameStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
			if page.Total != tt.wantTotal || page.Limit != tt.wantLimit || page.Offset != tt.wantOffset {
				t.Fatalf("page meta = total %d limit %d offset %d, want %d/%d/%d",
					page.Total, page.Limit, page.Offset, tt.wantTotal, tt.wantLimit, tt.wantOffset)
			}
			if len(tt.want) == 0 && !strings.Contains(rec.Body.String(), `"items":[]`) {
				t.Fatalf("empty items must be [], got %s", rec.Body.String())
			}
		})
	}
}

func TestEventsEndpointNewFilters(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	tests := []struct {
		name      string
		query     url.Values
		want      []string
		wantTotal int
	}{
		{"from inclusive", url.Values{"from": {t0.Add(2 * time.Second).Format(time.RFC3339)}}, []string{"e4", "e3", "e2"}, 3},
		{"to exclusive", url.Values{"to": {t0.Add(3 * time.Second).Format(time.RFC3339)}}, []string{"e2", "e1"}, 2},
		{"from and to", url.Values{"from": {t0.Add(2 * time.Second).Format(time.RFC3339)}, "to": {t0.Add(3 * time.Second).Format(time.RFC3339)}}, []string{"e2"}, 1},
		{"action", url.Values{"action": {"LOGIN_FAILED"}}, []string{"e4", "e1"}, 2},
		{"success true", url.Values{"success": {"true"}}, []string{"e3", "e2"}, 2},
		{"success false", url.Values{"success": {"false"}}, []string{"e4", "e1"}, 2},
		{"q principal case-insensitive", url.Values{"q": {"ALICE"}}, []string{"e3", "e1"}, 2},
		{"q action substring", url.Values{"q": {"create_table"}}, []string{"e2"}, 1},
		{"q client host", url.Values{"q": {"10.0.0.2"}}, []string{"e3"}, 1},
		{"q object name case-insensitive", url.Values{"q": {"DBO.T"}}, []string{"e2"}, 1},
		{"q database name", url.Values{"q": {"db1"}}, []string{"e4", "e1"}, 2},
		{"q no match", url.Values{"q": {"nobody"}}, []string{}, 0},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			rec := get(t, h, "/api/events?"+tt.query.Encode())
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			page := decodePage(t, rec.Body.Bytes())
			if got := eventIDs(page.Items); !sameStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
			if page.Total != tt.wantTotal {
				t.Fatalf("total = %d, want %d", page.Total, tt.wantTotal)
			}
		})
	}
}

func TestEventsEndpointObjectFilter(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	ctx := context.Background()
	base := time.Date(2026, 2, 1, 12, 0, 0, 0, time.UTC)
	add := func(id, instance, database string, object *string, seq uint64) {
		t.Helper()
		e := store.Event{
			ID: id, OccurredAt: base.Add(time.Duration(seq) * time.Second), ReceivedAt: base,
			InstanceID: instance, DatabaseName: strPtr(database), Engine: "sql_server",
			Category: "dml", Action: "SELECT", Principal: "p", ObjectName: object,
			Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: `{}`,
		}
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", id, err)
		}
	}
	add("obj1", "i1", "db1", strPtr("dbo.Clientes"), 10)
	add("obj2", "i2", "db1", strPtr("DBO.CLIENTES"), 20)
	add("obj3", "i1", "db2", strPtr("dbo.Clientes"), 30)
	add("obj4", "i1", "db1", strPtr("dbo.ClientesHist"), 40)
	add("obj5", "i1", "db1", nil, 50)
	tests := []struct {
		name  string
		query url.Values
		want  []string
	}{
		{"case-insensitive exact", url.Values{"object": {"dbo.clientes"}}, []string{"obj3", "obj2", "obj1"}},
		{"uppercase query", url.Values{"object": {"DBO.CLIENTES"}}, []string{"obj3", "obj2", "obj1"}},
		{"instance combined", url.Values{"object": {"dbo.clientes"}, "instance": {"i1"}}, []string{"obj3", "obj1"}},
		{"database combined", url.Values{"object": {"dbo.clientes"}, "database": {"db1"}}, []string{"obj2", "obj1"}},
		{"instance database combined", url.Values{"object": {"dbo.clientes"}, "instance": {"i1"}, "database": {"db1"}}, []string{"obj1"}},
		{"category action combined", url.Values{"object": {"dbo.clientes"}, "category": {"dml"}, "action": {"SELECT"}}, []string{"obj3", "obj2", "obj1"}},
		{"partial does not match", url.Values{"object": {"dbo.cliente"}}, []string{}},
		{"longer exact match", url.Values{"object": {"dbo.clienteshist"}}, []string{"obj4"}},
		{"unknown instance", url.Values{"object": {"dbo.clientes"}, "instance": {"nope"}}, []string{}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			rec := get(t, h, "/api/events?"+tt.query.Encode())
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			page := decodePage(t, rec.Body.Bytes())
			if got := eventIDs(page.Items); !sameStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
			if page.Total != len(tt.want) {
				t.Fatalf("total = %d, want %d", page.Total, len(tt.want))
			}
			if len(tt.want) == 0 && !strings.Contains(rec.Body.String(), `"items":[]`) {
				t.Fatalf("empty items must be [], got %s", rec.Body.String())
			}
		})
	}
}

func TestEventsEndpointQueryWildcardEscaping(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	base := time.Date(2026, 2, 1, 12, 0, 0, 0, time.UTC)
	makeEvent := func(id string, seq uint64, principal, action, host, object, db string) store.Event {
		return store.Event{
			ID: id, OccurredAt: base.Add(time.Duration(seq) * time.Second),
			ReceivedAt: base, InstanceID: "i1", DatabaseName: strPtr(db),
			Engine: "sql_server", Category: "login", Action: action, Principal: principal,
			ClientHost: strPtr(host), ObjectName: strPtr(object), Success: true,
			Severity: "info", SessionID: "s", SequenceNo: seq, Raw: `{}`,
		}
	}
	for _, e := range []store.Event{
		makeEvent("pct", 1, "100%_user", "LOGIN", "Host-A", "dbo.orders", "db1"),
		makeEvent("x", 2, "100X-user", "LOGOUT", "host-b", "dbo.other", "db2"),
		makeEvent("underscore", 3, "under_score", "CREATE_TABLE", "10.0.0.9", "dbo.sales_table", "sales_db"),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	tests := []struct {
		name  string
		query string
		want  []string
	}{
		{"percent literal", "%", []string{"pct"}},
		{"underscore literal", "_", []string{"underscore", "pct"}},
		{"combined wildcards literal", "100%_", []string{"pct"}},
		{"underscore term", "UNDER_SCORE", []string{"underscore"}},
		{"plain query", "100X", []string{"x"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			rec := get(t, h, "/api/events?"+url.Values{"q": {tt.query}}.Encode())
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			page := decodePage(t, rec.Body.Bytes())
			if got := eventIDs(page.Items); !sameStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
			if page.Total != len(tt.want) {
				t.Fatalf("total = %d, want %d", page.Total, len(tt.want))
			}
		})
	}
}

func TestEventsEndpointPagination(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	tests := []struct {
		name       string
		target     string
		want       []string
		wantTotal  int
		wantLimit  int
		wantOffset int
	}{
		{"defaults", "/api/events", []string{"e4", "e3", "e2", "e1"}, 4, 50, 0},
		{"limit and offset", "/api/events?limit=2&offset=1", []string{"e3", "e2"}, 4, 2, 1},
		{"offset last page", "/api/events?limit=2&offset=3", []string{"e1"}, 4, 2, 3},
		{"offset past end", "/api/events?offset=10", []string{}, 4, 50, 10},
		{"limit clamped to max", "/api/events?limit=999", []string{"e4", "e3", "e2", "e1"}, 4, 500, 0},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			rec := get(t, h, tt.target)
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			page := decodePage(t, rec.Body.Bytes())
			if got := eventIDs(page.Items); !sameStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
			if page.Total != tt.wantTotal || page.Limit != tt.wantLimit || page.Offset != tt.wantOffset {
				t.Fatalf("page meta = total %d limit %d offset %d, want %d/%d/%d",
					page.Total, page.Limit, page.Offset, tt.wantTotal, tt.wantLimit, tt.wantOffset)
			}
			if len(tt.want) == 0 && !strings.Contains(rec.Body.String(), `"items":[]`) {
				t.Fatalf("empty items must be [], got %s", rec.Body.String())
			}
		})
	}
}

func TestEventsEndpointCanonicalJSON(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	rec := get(t, h, "/api/events?instance=i1&limit=10")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	page := decodePage(t, rec.Body.Bytes())
	events := page.Items
	if len(events) != 3 {
		t.Fatalf("got %d events, want 3", len(events))
	}
	e3 := events[0]
	if e3["id"] != "e3" || e3["instance_id"] != "i1" || e3["database_name"] != nil ||
		e3["occurred_at"] != "2026-02-01T09:00:03Z" || e3["received_at"] != "2026-02-01T09:00:04Z" ||
		e3["engine"] != "sql_server" || e3["category"] != "login" || e3["action"] != "LOGIN_SUCCESS" ||
		e3["principal"] != "alice" || e3["client_host"] != "10.0.0.2" || e3["success"] != true ||
		e3["severity"] != "info" || e3["session_id"] != "s3" || e3["sequence_no"] != float64(3) ||
		e3["raw"] != `{"n":3}` {
		t.Fatalf("unexpected event JSON: %#v", e3)
	}
	if _, ok := e3["object_name"]; !ok {
		t.Fatalf("object_name missing: %#v", e3)
	}
	e2 := events[1]
	if e2["id"] != "e2" || e2["client_host"] != nil || e2["object_name"] != "dbo.t" || e2["success"] != true {
		t.Fatalf("unexpected event JSON: %#v", e2)
	}
	e1 := events[2]
	if e1["id"] != "e1" || e1["database_name"] != "db1" || e1["client_host"] != "10.0.0.1" || e1["success"] != false {
		t.Fatalf("unexpected event JSON: %#v", e1)
	}
}

func TestEventsEndpointApplicationName(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	base := time.Date(2026, 2, 1, 12, 0, 0, 0, time.UTC)
	if err := st.Insert(context.Background(), store.Event{
		ID: "app", OccurredAt: base, ReceivedAt: base, InstanceID: "i1", Engine: "sql_server",
		Category: "login", Action: "LOGIN", Principal: "p", ApplicationName: strPtr("Tableau Server"),
		Success: true, Severity: "info", SessionID: "s", SequenceNo: 100, Raw: "{}",
	}); err != nil {
		t.Fatal(err)
	}
	rec := get(t, h, "/api/events?q=tableau")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	page := decodePage(t, rec.Body.Bytes())
	if got := eventIDs(page.Items); !sameStrings(got, []string{"app"}) || page.Items[0]["application_name"] != "Tableau Server" {
		t.Fatalf("unexpected page: %#v", page.Items)
	}
	rec = get(t, h, "/api/events/app")
	var one map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &one); err != nil || one["application_name"] != "Tableau Server" {
		t.Fatalf("by id: %v %s", err, rec.Body.String())
	}
	rec = get(t, h, "/api/events/e1")
	one = nil
	if err := json.Unmarshal(rec.Body.Bytes(), &one); err != nil {
		t.Fatal(err)
	}
	if v, ok := one["application_name"]; !ok || v != nil {
		t.Fatalf("application_name = %v (present %v), want null", v, ok)
	}
}

func TestEventsEndpointStatement(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	base := time.Date(2026, 2, 1, 12, 0, 0, 0, time.UTC)
	if err := st.Insert(context.Background(), store.Event{
		ID: "stmt", OccurredAt: base, ReceivedAt: base, InstanceID: "i1", Engine: "sql_server",
		Category: "ddl", Action: "DROP_TABLE", Principal: "p", Statement: strPtr("DROP TABLE dbo.Clientes"),
		Success: true, Severity: "info", SessionID: "s", SequenceNo: 100, Raw: "{}",
	}); err != nil {
		t.Fatal(err)
	}
	rec := get(t, h, "/api/events/stmt")
	var one map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &one); err != nil || one["statement"] != "DROP TABLE dbo.Clientes" {
		t.Fatalf("by id: %v %s", err, rec.Body.String())
	}
	rec = get(t, h, "/api/events?statement="+url.QueryEscape("drop table DBO.clientes"))
	page := decodePage(t, rec.Body.Bytes())
	if got := eventIDs(page.Items); !sameStrings(got, []string{"stmt"}) {
		t.Fatalf("statement filter ids = %v", got)
	}
	rec = get(t, h, "/api/events/e1")
	one = nil
	if err := json.Unmarshal(rec.Body.Bytes(), &one); err != nil {
		t.Fatal(err)
	}
	if v, ok := one["statement"]; !ok || v != nil {
		t.Fatalf("statement = %v (present %v), want null", v, ok)
	}
}

func TestEventByIDEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	t.Run("found", func(t *testing.T) {
		rec := get(t, h, "/api/events/e2")
		if rec.Code != http.StatusOK {
			t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
		}
		if ct := rec.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
			t.Fatalf("content-type = %q", ct)
		}
		var ev map[string]any
		if err := json.Unmarshal(rec.Body.Bytes(), &ev); err != nil {
			t.Fatalf("decode event: %v", err)
		}
		if ev["id"] != "e2" || ev["instance_id"] != "i1" || ev["database_name"] != "db2" ||
			ev["action"] != "CREATE_TABLE" || ev["object_name"] != "dbo.t" || ev["success"] != true ||
			ev["occurred_at"] != "2026-02-01T09:00:02Z" {
			t.Fatalf("unexpected event: %#v", ev)
		}
	})
	for _, tt := range []struct{ name, target string }{
		{"missing", "/api/events/missing"},
		{"empty id", "/api/events/"},
		{"extra path", "/api/events/e2/extra"},
	} {
		t.Run(tt.name, func(t *testing.T) {
			rec := get(t, h, tt.target)
			if rec.Code != http.StatusNotFound {
				t.Fatalf("status = %d, want 404; body %s", rec.Code, rec.Body.String())
			}
			if ct := rec.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
				t.Fatalf("content-type = %q", ct)
			}
			var body map[string]any
			if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil || body["error"] == "" {
				t.Fatalf("want JSON error, got %s", rec.Body.String())
			}
		})
	}
	t.Run("method not allowed", func(t *testing.T) {
		req := httptest.NewRequest(http.MethodPost, "/api/events/e2", nil)
		req.Host = "127.0.0.1:8080"
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		if rec.Code != http.StatusMethodNotAllowed {
			t.Fatalf("status = %d, want 405", rec.Code)
		}
		if rec.Header().Get("Allow") != http.MethodGet {
			t.Fatalf("Allow = %q, want GET", rec.Header().Get("Allow"))
		}
	})
}

func TestEventsEndpointRejectsBadParams(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	tests := []struct {
		name   string
		target string
	}{
		{"non-numeric limit", "/api/events?limit=abc"},
		{"zero limit", "/api/events?limit=0"},
		{"negative limit", "/api/events?limit=-1"},
		{"non-numeric offset", "/api/events?offset=abc"},
		{"negative offset", "/api/events?offset=-1"},
		{"unknown category", "/api/events?category=bogus"},
		{"invalid success", "/api/events?success=maybe"},
		{"numeric success", "/api/events?success=1"},
		{"invalid from", "/api/events?from=not-a-time"},
		{"invalid to", "/api/events?to=2026-02-01"},
		{"invalid overview from", "/api/overview?from=not-a-time"},
		{"invalid overview to", "/api/overview?to=2026-02-01"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			rec := get(t, h, tt.target)
			if rec.Code != http.StatusBadRequest {
				t.Fatalf("status = %d, want 400; body %s", rec.Code, rec.Body.String())
			}
			if ct := rec.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
				t.Fatalf("content-type = %q", ct)
			}
			var body map[string]any
			if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
				t.Fatalf("decode error body: %v", err)
			}
			msg, ok := body["error"].(string)
			if !ok || msg == "" {
				t.Fatalf("want non-empty error field, got %s", rec.Body.String())
			}
		})
	}
	t.Run("method not allowed", func(t *testing.T) {
		req := httptest.NewRequest(http.MethodPost, "/api/events", nil)
		req.Host = "127.0.0.1:8080"
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		if rec.Code != http.StatusMethodNotAllowed {
			t.Fatalf("status = %d, want 405", rec.Code)
		}
		var body map[string]any
		if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil || body["error"] == "" {
			t.Fatalf("want JSON error, got %s", rec.Body.String())
		}
	})
	t.Run("unknown api route", func(t *testing.T) {
		rec := get(t, h, "/api/nope")
		if rec.Code != http.StatusNotFound {
			t.Fatalf("status = %d, want 404", rec.Code)
		}
		var body map[string]any
		if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil || body["error"] == "" {
			t.Fatalf("want JSON error, got %s", rec.Body.String())
		}
	})
}

func TestInstancesEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	rec := get(t, h, "/api/instances")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	if len(rows) != 2 {
		t.Fatalf("got %d instances, want 2: %s", len(rows), rec.Body.String())
	}
	first := rows[0]
	if first["id"] != "i1" || first["name"] != "i1" || first["engine"] != "unknown" ||
		first["host"] != "" || first["port"] != float64(0) || first["environment"] != "" ||
		first["event_count"] != float64(3) || first["last_event_at"] != "2026-02-01T09:00:03Z" ||
		first["agent_status"] != "online" || first["agent_last_seen_at"] != "2026-02-01T09:00:00Z" {
		t.Fatalf("unexpected i1 row: %#v", first)
	}
	cats, ok := first["categories"].([]any)
	if !ok || len(cats) != 0 {
		t.Fatalf("i1 categories = %#v, want []", first["categories"])
	}
	if len(first) != 13 || first["revoked"] != false || first["revoked_at"] != nil {
		t.Fatalf("i1 row has %d keys, want 13 (incl. revoked, revoked_at): %#v", len(first), first)
	}
	second := rows[1]
	if second["id"] != "i2" || second["event_count"] != float64(1) ||
		second["last_event_at"] != "2026-02-01T09:00:04Z" ||
		second["agent_last_seen_at"] != "2026-02-01T09:01:00Z" {
		t.Fatalf("unexpected i2 row: %#v", second)
	}
	for _, forbidden := range []string{"sql_username", "sql_password", "sql_password_enc", "password"} {
		if strings.Contains(rec.Body.String(), forbidden) {
			t.Fatalf("instances response exposes %q: %s", forbidden, rec.Body.String())
		}
	}
}

func TestInstancesEndpointExtendedFields(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	created := t0
	if err := st.SaveInstance(ctx, store.InstanceRecord{
		ID: "inst-1", Name: "Prod SQL", Engine: "sqlserver", Host: "db01.example",
		Port: 1433, Environment: "prod", SQLUsername: "sqlaudit_reader",
		SQLPasswordEnc: []byte("super-secret-password"), Categories: "login,permission,ddl",
		CreatedAt: created, UpdatedAt: created,
	}); err != nil {
		t.Fatalf("save inst-1: %v", err)
	}
	if err := st.SaveInstance(ctx, store.InstanceRecord{
		ID: "inst-2", Name: "Empty SQL", Engine: "sqlserver", Host: "db02.example",
		Port: 1434, Environment: "dev", Categories: "",
		CreatedAt: created, UpdatedAt: created,
	}); err != nil {
		t.Fatalf("save inst-2: %v", err)
	}
	if err := st.UpsertAgent(ctx, "ag-1", "inst-1", "2.0.0", t0); err != nil {
		t.Fatalf("upsert agent: %v", err)
	}
	if err := st.Insert(ctx, store.Event{
		ID: "ev1", OccurredAt: t0.Add(5 * time.Second), ReceivedAt: t0.Add(6 * time.Second),
		InstanceID: "inst-1", DatabaseName: strPtr("db1"), Engine: "sql_server",
		Category: "ddl", Action: "CREATE_TABLE", Principal: "alice", Success: true,
		Severity: "info", SessionID: "s", SequenceNo: 1, Raw: `{}`,
	}); err != nil {
		t.Fatalf("insert event: %v", err)
	}
	rec := get(t, h, "/api/instances")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	if len(rows) != 2 {
		t.Fatalf("got %d rows, want 2: %s", len(rows), rec.Body.String())
	}
	row := rows[0]
	if row["id"] != "inst-1" || row["name"] != "Prod SQL" || row["engine"] != "sqlserver" ||
		row["host"] != "db01.example" || row["port"] != float64(1433) || row["environment"] != "prod" ||
		row["event_count"] != float64(1) || row["last_event_at"] != "2026-02-01T09:00:05Z" ||
		row["agent_status"] != "online" || row["agent_last_seen_at"] != "2026-02-01T09:00:00Z" {
		t.Fatalf("unexpected inst-1 row: %#v", row)
	}
	cats, ok := row["categories"].([]any)
	if !ok || len(cats) != 3 || cats[0] != "login" || cats[1] != "permission" || cats[2] != "ddl" {
		t.Fatalf("inst-1 categories = %#v", row["categories"])
	}
	empty := rows[1]
	if empty["id"] != "inst-2" || empty["port"] != float64(1434) || empty["environment"] != "dev" ||
		empty["event_count"] != float64(0) {
		t.Fatalf("unexpected inst-2 row: %#v", empty)
	}
	for _, key := range []string{"last_event_at", "agent_status", "agent_last_seen_at"} {
		v, present := empty[key]
		if !present || v != nil {
			t.Fatalf("inst-2 %s = %#v (present %v), want null", key, v, present)
		}
	}
	emptyCats, ok := empty["categories"].([]any)
	if !ok || len(emptyCats) != 0 {
		t.Fatalf("inst-2 categories = %#v, want []", empty["categories"])
	}
	for _, secret := range []string{"super-secret-password", "sqlaudit_reader", "sql_password_enc", "sql_username"} {
		if strings.Contains(rec.Body.String(), secret) {
			t.Fatalf("instances response leaked %q: %s", secret, rec.Body.String())
		}
	}
}

func TestDatabasesEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	rec := get(t, h, "/api/databases")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	want := []struct {
		instance string
		database string
		count    float64
		last     string
	}{
		{"i1", "db1", 1, "2026-02-01T09:00:01Z"},
		{"i1", "db2", 1, "2026-02-01T09:00:02Z"},
		{"i2", "db1", 1, "2026-02-01T09:00:04Z"},
	}
	if len(rows) != len(want) {
		t.Fatalf("got %d databases, want %d: %s", len(rows), len(want), rec.Body.String())
	}
	for i, w := range want {
		if rows[i]["instance_id"] != w.instance || rows[i]["database_name"] != w.database ||
			rows[i]["event_count"] != w.count || rows[i]["last_event_at"] != w.last {
			t.Fatalf("row %d = %#v, want %+v", i, rows[i], w)
		}
	}
	t.Run("filtered by instance", func(t *testing.T) {
		rec := get(t, h, "/api/databases?instance=i1")
		if rec.Code != http.StatusOK {
			t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
		}
		filtered := decodeObjects(t, rec.Body.Bytes())
		if len(filtered) != 2 || filtered[0]["instance_id"] != "i1" || filtered[1]["instance_id"] != "i1" {
			t.Fatalf("got %#v, want two i1 rows", filtered)
		}
	})
	t.Run("unknown instance", func(t *testing.T) {
		rec := get(t, h, "/api/databases?instance=nope")
		if rec.Code != http.StatusOK {
			t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
		}
		if strings.TrimSpace(rec.Body.String()) != "[]" {
			t.Fatalf("body = %s, want []", rec.Body.String())
		}
	})
}

func TestAgentsEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	rec := get(t, h, "/api/agents")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	if len(rows) != 2 {
		t.Fatalf("got %d agents, want 2: %s", len(rows), rec.Body.String())
	}
	first := rows[0]
	if first["id"] != "ag1" || first["instance_id"] != "i1" || first["version"] != "1.2.3" ||
		first["status"] != "online" || first["online"] != false ||
		first["last_seen_at"] != "2026-02-01T09:00:00Z" ||
		first["latest_version"] != "dev" || first["update_available"] != false {
		t.Fatalf("unexpected ag1 row: %#v", first)
	}
	second := rows[1]
	if second["id"] != "ag2" || second["instance_id"] != "i2" || second["online"] != false ||
		second["last_seen_at"] != "2026-02-01T09:01:00Z" ||
		second["latest_version"] != "dev" || second["update_available"] != false {
		t.Fatalf("unexpected ag2 row: %#v", second)
	}
	if _, ok := first["health"].(map[string]any); !ok || len(first) != 12 || first["revoked"] != false || first["revoked_at"] != nil {
		t.Fatalf("agent row has %d keys, want 12 (incl. revoked, revoked_at, update_target, health): %#v", len(first), first)
	}
}

func TestAgentsUpdateAvailable(t *testing.T) {
	h, st := newTestHandlerWithVersion(t, "0.1.6")
	ctx := context.Background()
	now := time.Now().UTC()
	cases := []struct {
		id      string
		version string
		want    bool
	}{
		{"ag-same", "0.1.6", false},
		{"ag-old", "0.1.0", true},
		{"ag-empty", "", false},
		{"ag-dev", "dev", false},
	}
	for _, tc := range cases {
		if err := st.UpsertAgent(ctx, tc.id, "i-"+tc.id, tc.version, now); err != nil {
			t.Fatalf("upsert %s: %v", tc.id, err)
		}
	}
	rec := get(t, h, "/api/agents")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	byID := map[string]map[string]any{}
	for _, row := range decodeObjects(t, rec.Body.Bytes()) {
		id, _ := row["id"].(string)
		byID[id] = row
	}
	if len(byID) != len(cases) {
		t.Fatalf("got %d agents, want %d", len(byID), len(cases))
	}
	for _, tc := range cases {
		row, ok := byID[tc.id]
		if !ok {
			t.Fatalf("missing agent %s in %v", tc.id, byID)
		}
		if row["version"] != tc.version || row["latest_version"] != "0.1.6" || row["update_available"] != tc.want {
			t.Fatalf("agent %s row = %#v, want version=%q latest=0.1.6 update=%v", tc.id, row, tc.version, tc.want)
		}
	}
}

func TestAgentsUpdateAvailableDevControlPlane(t *testing.T) {
	h, st := newTestHandlerWithVersion(t, "dev")
	ctx := context.Background()
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "ag-old", "i-old", "0.1.0", now); err != nil {
		t.Fatalf("upsert: %v", err)
	}
	rec := get(t, h, "/api/agents")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	if len(rows) != 1 {
		t.Fatalf("got %d agents, want 1", len(rows))
	}
	if rows[0]["latest_version"] != "dev" || rows[0]["update_available"] != false {
		t.Fatalf("unexpected row: %#v", rows[0])
	}
}

func TestAgentsOnlineDerivedFromLastSeen(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "ag-now", "i1", "1.0.0", now); err != nil {
		t.Fatalf("upsert ag-now: %v", err)
	}
	if err := st.UpsertAgent(ctx, "ag-old", "i2", "1.0.0", now.Add(-3*time.Minute)); err != nil {
		t.Fatalf("upsert ag-old: %v", err)
	}
	rec := get(t, h, "/api/agents")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	if len(rows) != 2 {
		t.Fatalf("got %d agents, want 2", len(rows))
	}
	if rows[0]["id"] != "ag-now" || rows[0]["online"] != true || rows[0]["status"] != "online" {
		t.Fatalf("unexpected fresh agent: %#v", rows[0])
	}
	if rows[1]["id"] != "ag-old" || rows[1]["online"] != false || rows[1]["status"] != "online" {
		t.Fatalf("unexpected stale agent: %#v", rows[1])
	}
}

func TestOverviewEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	rec := get(t, h, "/api/overview")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	var body map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatalf("decode: %v", err)
	}
	if body["event_count"] != float64(4) || body["agents_online"] != float64(0) ||
		body["last_event_at"] != "2026-02-01T09:00:04Z" || body["version"] != "dev" {
		t.Fatalf("unexpected overview: %#v", body)
	}
	byCat := decodeCounts(t, body["events_by_category"])
	want := map[string]int64{"login": 3, "ddl": 1}
	if !equalCounts(byCat, want) {
		t.Fatalf("events_by_category = %#v, want %v", byCat, want)
	}
	if _, ok := body["agents_health"].(map[string]any); !ok || len(body) != 6 {
		t.Fatalf("overview has %d keys, want 6 (incl. agents_health): %#v", len(body), body)
	}
	if _, ok := body["active_agents"]; ok {
		t.Fatalf("overview still exposes active_agents: %#v", body)
	}
}

func TestOverviewReportsInjectedVersion(t *testing.T) {
	h, _ := newTestHandlerWithVersion(t, "0.1.6")
	rec := get(t, h, "/api/overview")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	var body map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatalf("decode: %v", err)
	}
	if body["version"] != "0.1.6" {
		t.Fatalf("version = %#v, want 0.1.6", body["version"])
	}
}

func TestOverviewScopedMatchesEvents(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	tests := []struct {
		name      string
		query     url.Values
		wantCount int64
		wantCat   map[string]int64
		wantLast  any
	}{
		{"instance i1", url.Values{"instance": {"i1"}}, 3, map[string]int64{"login": 2, "ddl": 1}, "2026-02-01T09:00:03Z"},
		{"database db1", url.Values{"database": {"db1"}}, 2, map[string]int64{"login": 2}, "2026-02-01T09:00:04Z"},
		{"instance i1 database db1", url.Values{"instance": {"i1"}, "database": {"db1"}}, 1, map[string]int64{"login": 1}, "2026-02-01T09:00:01Z"},
		{"time window", url.Values{
			"from": {t0.Add(2 * time.Second).Format(time.RFC3339)},
			"to":   {t0.Add(4 * time.Second).Format(time.RFC3339)},
		}, 2, map[string]int64{"login": 1, "ddl": 1}, "2026-02-01T09:00:03Z"},
		{"from only", url.Values{"from": {t0.Add(2 * time.Second).Format(time.RFC3339)}}, 3, map[string]int64{"login": 2, "ddl": 1}, "2026-02-01T09:00:04Z"},
		{"to only", url.Values{"to": {t0.Add(3 * time.Second).Format(time.RFC3339)}}, 2, map[string]int64{"login": 1, "ddl": 1}, "2026-02-01T09:00:02Z"},
		{"unknown instance", url.Values{"instance": {"nope"}}, 0, map[string]int64{}, nil},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			overviewTarget := "/api/overview"
			eventsTarget := "/api/events?limit=500"
			if len(tt.query) > 0 {
				overviewTarget += "?" + tt.query.Encode()
				eventsTarget += "&" + tt.query.Encode()
			}
			rec := get(t, h, overviewTarget)
			if rec.Code != http.StatusOK {
				t.Fatalf("overview status = %d, body %s", rec.Code, rec.Body.String())
			}
			var body map[string]any
			if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
				t.Fatalf("decode overview: %v", err)
			}
			if body["event_count"] != float64(tt.wantCount) {
				t.Fatalf("event_count = %#v, want %d", body["event_count"], tt.wantCount)
			}
			byCat := decodeCounts(t, body["events_by_category"])
			if !equalCounts(byCat, tt.wantCat) {
				t.Fatalf("events_by_category = %#v, want %v", byCat, tt.wantCat)
			}
			if body["last_event_at"] != tt.wantLast {
				t.Fatalf("last_event_at = %#v, want %#v", body["last_event_at"], tt.wantLast)
			}
			evRec := get(t, h, eventsTarget)
			if evRec.Code != http.StatusOK {
				t.Fatalf("events status = %d, body %s", evRec.Code, evRec.Body.String())
			}
			page := decodePage(t, evRec.Body.Bytes())
			if int64(page.Total) != tt.wantCount || int64(len(page.Items)) != tt.wantCount {
				t.Fatalf("events total = %d len = %d, overview = %d", page.Total, len(page.Items), tt.wantCount)
			}
			if gotCat := categoryCounts(page.Items); !equalCounts(gotCat, tt.wantCat) {
				t.Fatalf("event category counts = %v, overview = %v", gotCat, tt.wantCat)
			}
			if tt.wantCount > 0 {
				if page.Items[0]["occurred_at"] != body["last_event_at"] {
					t.Fatalf("events newest occurred_at = %v, overview last_event_at = %v", page.Items[0]["occurred_at"], body["last_event_at"])
				}
			} else if body["last_event_at"] != nil {
				t.Fatalf("empty overview last_event_at = %#v, want nil", body["last_event_at"])
			}
		})
	}
}

func TestOverviewAgentsOnlineScoped(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "ag-now", "i1", "1.0.0", now); err != nil {
		t.Fatalf("upsert ag-now: %v", err)
	}
	if err := st.UpsertAgent(ctx, "ag-old", "i2", "1.0.0", now.Add(-3*time.Minute)); err != nil {
		t.Fatalf("upsert ag-old: %v", err)
	}
	for _, e := range []store.Event{
		{
			ID: "ev1", OccurredAt: now.Add(-30 * time.Second), ReceivedAt: now,
			InstanceID: "i1", DatabaseName: strPtr("db1"), Engine: "sql_server",
			Category: "login", Action: "LOGIN_SUCCESS", Principal: "alice", Success: true,
			Severity: "info", SessionID: "s", SequenceNo: 1, Raw: `{}`,
		},
		{
			ID: "ev2", OccurredAt: now.Add(-20 * time.Second), ReceivedAt: now,
			InstanceID: "i2", DatabaseName: strPtr("db2"), Engine: "sql_server",
			Category: "login", Action: "LOGIN_SUCCESS", Principal: "bob", Success: true,
			Severity: "info", SessionID: "s", SequenceNo: 1, Raw: `{}`,
		},
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	tests := []struct {
		name string
		path string
		want int
	}{
		{"all", "/api/overview", 1},
		{"instance i1", "/api/overview?instance=i1", 1},
		{"instance i2", "/api/overview?instance=i2", 0},
		{"database db1", "/api/overview?database=db1", 1},
		{"database db2", "/api/overview?database=db2", 0},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			rec := get(t, h, tt.path)
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			var body map[string]any
			if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
				t.Fatalf("decode: %v", err)
			}
			if body["agents_online"] != float64(tt.want) {
				t.Fatalf("agents_online = %#v, want %d", body["agents_online"], tt.want)
			}
		})
	}
}

func TestEmptyCollectionsAreArrays(t *testing.T) {
	h, _ := newTestHandler(t)
	for _, target := range []string{"/api/instances", "/api/databases", "/api/agents"} {
		t.Run(target, func(t *testing.T) {
			rec := get(t, h, target)
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			if got := strings.TrimSpace(rec.Body.String()); got != "[]" {
				t.Fatalf("body = %s, want []", got)
			}
		})
	}
	t.Run("/api/events", func(t *testing.T) {
		rec := get(t, h, "/api/events")
		if rec.Code != http.StatusOK {
			t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
		}
		if !strings.Contains(rec.Body.String(), `"items":[]`) {
			t.Fatalf("body = %s, want empty items array", rec.Body.String())
		}
		page := decodePage(t, rec.Body.Bytes())
		if len(page.Items) != 0 || page.Total != 0 || page.Limit != 50 || page.Offset != 0 {
			t.Fatalf("unexpected empty page: %+v", page)
		}
	})
	rec := get(t, h, "/api/overview")
	if rec.Code != http.StatusOK {
		t.Fatalf("overview status = %d", rec.Code)
	}
	var body map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatalf("decode overview: %v", err)
	}
	if body["event_count"] != float64(0) || body["agents_online"] != float64(0) || body["last_event_at"] != nil {
		t.Fatalf("unexpected empty overview: %#v", body)
	}
	if byCat, ok := body["events_by_category"].(map[string]any); !ok || len(byCat) != 0 {
		t.Fatalf("events_by_category = %#v, want {}", body["events_by_category"])
	}
}

func TestRootServesAppShellAndStaticAssets(t *testing.T) {
	h, _ := newTestHandler(t)
	rec := get(t, h, "/")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d", rec.Code)
	}
	if ct := rec.Header().Get("Content-Type"); !strings.Contains(ct, "text/html") {
		t.Fatalf("content-type = %q", ct)
	}
	html := rec.Body.String()
	if !strings.Contains(html, "SQL Audit") {
		t.Fatalf("index.html missing app title")
	}
	for _, forbidden := range []string{"http://", "https://", "cdn."} {
		if strings.Contains(strings.ToLower(html), forbidden) {
			t.Fatalf("index.html references external resource %q", forbidden)
		}
	}
	if !strings.Contains(html, `type="module"`) {
		t.Fatalf("index.html missing module script entrypoint: %s", html)
	}

	refs := regexp.MustCompile(`(?:src|href)="(/[^"]+)"`).FindAllStringSubmatch(html, -1)
	var jsAssets, cssAssets []string
	var scripts strings.Builder
	for _, match := range refs {
		ref := match[1]
		if !strings.HasPrefix(ref, "/assets/") {
			t.Fatalf("unexpected asset reference %q", ref)
		}
		asset := get(t, h, ref)
		if asset.Code != http.StatusOK {
			t.Fatalf("asset %s status = %d", ref, asset.Code)
		}
		body := asset.Body.String()
		if strings.Contains(strings.ToLower(body), "cdn.") {
			t.Fatalf("asset %s references external CDN", ref)
		}
		switch {
		case strings.HasSuffix(ref, ".js"):
			jsAssets = append(jsAssets, ref)
			scripts.WriteString(body)
		case strings.HasSuffix(ref, ".css"):
			cssAssets = append(cssAssets, ref)
			if !strings.Contains(body, "monospace") {
				t.Fatalf("asset %s missing monospace theme", ref)
			}
			if strings.Contains(body, "http://") || strings.Contains(body, "https://") {
				t.Fatalf("asset %s references an external resource", ref)
			}
		}
	}
	if len(jsAssets) == 0 || len(cssAssets) == 0 {
		t.Fatalf("index.html must reference local JS and CSS assets, got js=%v css=%v", jsAssets, cssAssets)
	}
	script := scripts.String()
	for _, want := range []string{
		"/api/events", "/api/instances", "/api/databases", "/api/agents", "/api/overview",
		"No events yet", "setInterval", "Audit log", "Instances", "Databases", "Agents",
	} {
		if !strings.Contains(script, want) {
			t.Fatalf("app bundle missing %q", want)
		}
	}
	// The Svelte runtime embeds inert XML namespace and error-doc URLs as string
	// literals; any other absolute URL would be an external resource reference.
	urls := regexp.MustCompile(`https?://[^\s"'<>\x60]+`).FindAllString(script, -1)
	for _, u := range urls {
		if !strings.HasPrefix(u, "http://www.w3.org/") && !strings.HasPrefix(u, "https://svelte.dev/e/") {
			t.Fatalf("app bundle references external URL %q", u)
		}
	}
}

func TestEventDetailPartsAndListMarker(t *testing.T) {
	h, st := newTestHandler(t)
	at := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	insert := func(id, session string, seq uint64, at time.Time, stmt *string, raw ...string) {
		t.Helper()
		e := store.Event{
			ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: "dml", Action: "SELECT", Principal: "p", Success: true, Severity: "info",
			SessionID: session, SequenceNo: seq, Raw: "{}", Statement: stmt,
		}
		if len(raw) > 0 {
			e.Raw = raw[0]
		}
		if err := st.Insert(context.Background(), e); err != nil {
			t.Fatalf("insert %s: %v", id, err)
		}
	}
	insert("p1", "s1", 1, at, strPtr("SELECT *"), `{"sequence_group_id":"0a","sequence_number":1}`)
	insert("p2", "s1", 2, at, strPtr("FROM t"), `{"sequence_group_id":"0a","sequence_number":2}`)
	insert("p3", "s1", 3, at, strPtr("WHERE x = 1"), `{"sequence_group_id":"0a","sequence_number":3}`)
	insert("solo", "s2", 4, at, strPtr("single statement"))

	var detail struct {
		Parts []struct {
			ID         string  `json:"id"`
			SequenceNo uint64  `json:"sequence_no"`
			Statement  *string `json:"statement"`
			IsThis     bool    `json:"is_this"`
		} `json:"parts"`
		JoinedStatement string `json:"joined_statement"`
	}
	rec := get(t, h, "/api/events/p2")
	if rec.Code != http.StatusOK {
		t.Fatalf("detail = %d %s", rec.Code, rec.Body)
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &detail); err != nil {
		t.Fatal(err)
	}
	if len(detail.Parts) != 3 || detail.JoinedStatement != "SELECT *\nFROM t\nWHERE x = 1" {
		t.Fatalf("detail parts = %+v joined %q", detail.Parts, detail.JoinedStatement)
	}
	for i, p := range detail.Parts {
		if p.ID != []string{"p1", "p2", "p3"}[i] || p.SequenceNo != uint64(i+1) || p.Statement == nil {
			t.Fatalf("part %d = %+v", i, p)
		}
		if p.IsThis != (p.ID == "p2") {
			t.Fatalf("part %s is_this = %v", p.ID, p.IsThis)
		}
	}

	var single struct {
		Parts           []json.RawMessage `json:"parts"`
		JoinedStatement string            `json:"joined_statement"`
	}
	if err := json.Unmarshal(get(t, h, "/api/events/solo").Body.Bytes(), &single); err != nil {
		t.Fatal(err)
	}
	if len(single.Parts) != 1 || single.JoinedStatement != "single statement" {
		t.Fatalf("single parts = %d joined %q", len(single.Parts), single.JoinedStatement)
	}

	page := decodePage(t, get(t, h, "/api/events").Body.Bytes())
	marked := map[string]bool{}
	for _, item := range page.Items {
		marked[item["id"].(string)] = item["split_part"] == true
	}
	if !marked["p1"] || !marked["p2"] || !marked["p3"] || marked["solo"] {
		t.Fatalf("split markers = %v, want p1,p2,p3 only", marked)
	}
}
