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
)

func strPtr(s string) *string { return &s }

func newTestHandler(t *testing.T) (http.Handler, *store.Store) {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return api.NewHandler(st, log), st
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

func decodeEvents(t *testing.T, body []byte) []map[string]any {
	t.Helper()
	var events []map[string]any
	if err := json.Unmarshal(body, &events); err != nil {
		t.Fatalf("decode events %s: %v", body, err)
	}
	return events
}

func eventIDs(events []map[string]any) []string {
	ids := make([]string, len(events))
	for i, e := range events {
		ids[i], _ = e["id"].(string)
	}
	return ids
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
			if got := len(decodeEvents(t, rec.Body.Bytes())); got != 4 {
				t.Fatalf("got %d events, want 4", got)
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
		name  string
		query url.Values
		want  []string
	}{
		{"no filters", nil, []string{"e4", "e3", "e2", "e1"}},
		{"instance", url.Values{"instance": {"i1"}}, []string{"e3", "e2", "e1"}},
		{"database", url.Values{"database": {"db1"}}, []string{"e4", "e1"}},
		{"category", url.Values{"category": {"ddl"}}, []string{"e2"}},
		{"instance+database", url.Values{"instance": {"i1"}, "database": {"db1"}}, []string{"e1"}},
		{"instance+database+category", url.Values{"instance": {"i1"}, "database": {"db2"}, "category": {"ddl"}}, []string{"e2"}},
		{"limit", url.Values{"limit": {"2"}}, []string{"e4", "e3"}},
		{"limit with filter", url.Values{"instance": {"i1"}, "limit": {"1"}}, []string{"e3"}},
		{"unknown instance", url.Values{"instance": {"nope"}}, []string{}},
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
			events := decodeEvents(t, rec.Body.Bytes())
			got := eventIDs(events)
			if len(got) != len(tt.want) || strings.Join(got, ",") != strings.Join(tt.want, ",") {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
			if len(tt.want) == 0 && strings.TrimSpace(rec.Body.String()) != "[]" {
				t.Fatalf("empty result must be [], got %s", rec.Body.String())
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
	events := decodeEvents(t, rec.Body.Bytes())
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
		{"unknown category", "/api/events?category=bogus"},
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
	var rows []map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &rows); err != nil {
		t.Fatalf("decode: %v", err)
	}
	if len(rows) != 2 {
		t.Fatalf("got %d instances, want 2: %s", len(rows), rec.Body.String())
	}
	if rows[0]["id"] != "i1" || rows[0]["name"] != "i1" || rows[0]["engine"] != "unknown" ||
		rows[0]["host"] != "" || rows[0]["event_count"] != float64(3) {
		t.Fatalf("unexpected i1 row: %#v", rows[0])
	}
	if rows[1]["id"] != "i2" || rows[1]["event_count"] != float64(1) {
		t.Fatalf("unexpected i2 row: %#v", rows[1])
	}
}

func TestDatabasesEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	rec := get(t, h, "/api/databases")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	var rows []map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &rows); err != nil {
		t.Fatalf("decode: %v", err)
	}
	want := []struct {
		instance string
		database string
		count    float64
	}{{"i1", "db1", 1}, {"i1", "db2", 1}, {"i2", "db1", 1}}
	if len(rows) != len(want) {
		t.Fatalf("got %d databases, want %d: %s", len(rows), len(want), rec.Body.String())
	}
	for i, w := range want {
		if rows[i]["instance_id"] != w.instance || rows[i]["database_name"] != w.database ||
			rows[i]["event_count"] != w.count {
			t.Fatalf("row %d = %#v, want %+v", i, rows[i], w)
		}
	}
}

func TestAgentsEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	rec := get(t, h, "/api/agents")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	var rows []map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &rows); err != nil {
		t.Fatalf("decode: %v", err)
	}
	if len(rows) != 2 {
		t.Fatalf("got %d agents, want 2: %s", len(rows), rec.Body.String())
	}
	first := rows[0]
	if first["id"] != "ag1" || first["instance_id"] != "i1" || first["version"] != "1.2.3" ||
		first["status"] != "online" || first["last_seen_at"] != "2026-02-01T09:00:00Z" {
		t.Fatalf("unexpected ag1 row: %#v", first)
	}
	second := rows[1]
	if second["id"] != "ag2" || second["instance_id"] != "i2" || second["last_seen_at"] != "2026-02-01T09:01:00Z" {
		t.Fatalf("unexpected ag2 row: %#v", second)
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
	if body["event_count"] != float64(4) || body["active_agents"] != float64(2) {
		t.Fatalf("unexpected overview: %#v", body)
	}
	byCat, ok := body["events_by_category"].(map[string]any)
	if !ok {
		t.Fatalf("events_by_category missing or wrong type: %#v", body)
	}
	if byCat["login"] != float64(3) || byCat["ddl"] != float64(1) || len(byCat) != 2 {
		t.Fatalf("events_by_category = %#v", byCat)
	}
}

func TestEmptyCollectionsAreArrays(t *testing.T) {
	h, _ := newTestHandler(t)
	for _, target := range []string{"/api/events", "/api/instances", "/api/databases", "/api/agents"} {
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
	rec := get(t, h, "/api/overview")
	if rec.Code != http.StatusOK {
		t.Fatalf("overview status = %d", rec.Code)
	}
	var body map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatalf("decode overview: %v", err)
	}
	if body["event_count"] != float64(0) || body["active_agents"] != float64(0) {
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
		"No events yet", "setInterval", "Global", "Instances", "Databases", "Agents",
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
