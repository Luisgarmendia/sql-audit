package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

type logsPage struct {
	Items []map[string]any `json:"items"`
	Total int              `json:"total"`
}

func seedAgentLogs(t *testing.T, st *store.Store, instance string, entries ...store.AgentLog) {
	t.Helper()
	if _, err := st.InsertAgentLogs(context.Background(), instance, entries, time.Now().UTC()); err != nil {
		t.Fatalf("insert agent logs: %v", err)
	}
}

func seedLogStore(t *testing.T, st *store.Store) {
	t.Helper()
	seedAgentLogs(t, st, "i1",
		store.AgentLog{TimestampUnixMs: 1000, Level: "info", Target: "agent_core::client", Message: "connected"},
		store.AgentLog{TimestampUnixMs: 3000, Level: "error", Target: "agent_core::sqlserver", Message: "boom"},
	)
	seedAgentLogs(t, st, "i2",
		store.AgentLog{TimestampUnixMs: 2000, Level: "info", Target: "agent_core::buffer", Message: "buffer full"},
	)
}

func decodeLogs(t *testing.T, body []byte) logsPage {
	t.Helper()
	var page logsPage
	if err := json.Unmarshal(body, &page); err != nil {
		t.Fatalf("decode logs page %s: %v", body, err)
	}
	return page
}

func viewerToken(t *testing.T, st *store.Store) string {
	t.Helper()
	token := "viewer-" + t.Name()
	now := time.Now().UTC()
	if err := st.CreateSession(context.Background(), store.Session{
		TokenHash: auth.HashToken(token), Username: "viewer", DisplayName: "Viewer", Role: auth.RoleViewer,
		CreatedAt: now, ExpiresAt: now.Add(time.Hour), LastSeenAt: now,
	}); err != nil {
		t.Fatalf("create viewer session: %v", err)
	}
	return token
}

func TestLogsEndpointFiltersAndCursor(t *testing.T) {
	h, st := newTestHandler(t)
	seedLogStore(t, st)

	rec := get(t, h, "/api/logs")
	if rec.Code != http.StatusOK {
		t.Fatalf("GET /api/logs = %d %s", rec.Code, rec.Body)
	}
	page := decodeLogs(t, rec.Body.Bytes())
	if page.Total != 3 || len(page.Items) != 3 {
		t.Fatalf("unfiltered = %d items, total %d; want 3/3", len(page.Items), page.Total)
	}
	if page.Items[0]["instance_id"] != "i1" || page.Items[0]["message"] != "boom" {
		t.Fatalf("not newest first: %v", page.Items[0])
	}
	for _, field := range []string{"id", "instance_id", "timestamp", "timestamp_unix_ms", "level", "target", "message"} {
		if _, ok := page.Items[0][field]; !ok {
			t.Errorf("item misses %q: %v", field, page.Items[0])
		}
	}
	if _, ok := page.Items[0]["timestamp"].(string); !ok {
		t.Errorf("timestamp is not a string: %v", page.Items[0]["timestamp"])
	}

	page = decodeLogs(t, get(t, h, "/api/logs?instance_id=i1").Body.Bytes())
	if page.Total != 2 || len(page.Items) != 2 {
		t.Fatalf("instance filter = %d items, total %d; want 2/2", len(page.Items), page.Total)
	}
	page = decodeLogs(t, get(t, h, "/api/logs?level=ERROR").Body.Bytes())
	if page.Total != 1 || page.Items[0]["level"] != "error" {
		t.Fatalf("level filter = %+v", page)
	}

	first := decodeLogs(t, get(t, h, "/api/logs?limit=2").Body.Bytes())
	if first.Total != 3 || len(first.Items) != 2 {
		t.Fatalf("first page = %d items, total %d; want 2/3", len(first.Items), first.Total)
	}
	cursor, _ := first.Items[1]["id"].(string)
	second := decodeLogs(t, get(t, h, "/api/logs?before="+cursor).Body.Bytes())
	if second.Total != 3 || len(second.Items) != 1 {
		t.Fatalf("second page = %d items, total %d; want 1/3", len(second.Items), second.Total)
	}
	if second.Items[0]["id"] == first.Items[0]["id"] || second.Items[0]["id"] == cursor {
		t.Fatalf("cursor repeated an item: %v", second.Items[0])
	}

	for _, target := range []string{
		"/api/logs?before=nope",
		"/api/logs?level=bogus",
		"/api/logs?limit=0",
		"/api/logs?limit=x",
	} {
		if rec := get(t, h, target); rec.Code != http.StatusBadRequest {
			t.Errorf("GET %s = %d, want 400", target, rec.Code)
		}
	}
}

func TestLogsEndpointEmptyItemsIsAnArray(t *testing.T) {
	h, _ := newTestHandler(t)
	rec := get(t, h, "/api/logs")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d", rec.Code)
	}
	var body map[string]json.RawMessage
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatal(err)
	}
	if string(body["items"]) != "[]" {
		t.Fatalf("items = %s, want []", body["items"])
	}
	if string(body["total"]) != "0" {
		t.Fatalf("total = %s, want 0", body["total"])
	}
}

func TestLogsEndpointViewerCanReadButNotWrite(t *testing.T) {
	h, st := newTestHandler(t)
	seedLogStore(t, st)
	token := viewerToken(t, st)

	r := httptest.NewRequest(http.MethodGet, "/api/logs", nil)
	r.Host = "127.0.0.1:8080"
	r.Header.Set("Authorization", "Bearer "+token)
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusOK {
		t.Fatalf("viewer GET /api/logs = %d %s", w.Code, w.Body)
	}

	r = httptest.NewRequest(http.MethodPost, "/api/logs", nil)
	r.Host = "127.0.0.1:8080"
	r.Header.Set("Authorization", "Bearer "+token)
	w = httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusForbidden {
		t.Fatalf("viewer POST /api/logs = %d, want 403", w.Code)
	}
}
