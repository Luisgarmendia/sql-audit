package api_test

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/version"
)

func agentUpdateReq(h http.Handler, method, target string, auth bool) *httptest.ResponseRecorder {
	req := httptest.NewRequest(method, target, nil)
	req.Host = "127.0.0.1:8080"
	if !auth {
		req.Header.Set("Authorization", "Bearer wrong")
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func TestAgentUpdateSetAndClear(t *testing.T) {
	h, st := newTestHandlerWithVersion(t, "0.2.0")
	ctx := context.Background()
	if err := st.UpsertAgent(ctx, "ag-old", "i1", "0.1.0", time.Now()); err != nil {
		t.Fatal(err)
	}
	rec := agentUpdateReq(h, http.MethodPost, "/api/agents/ag-old/update", true)
	if rec.Code != http.StatusAccepted || strings.TrimSpace(rec.Body.String()) != `{"agent_id":"ag-old","target_version":"0.2.0"}` {
		t.Fatalf("POST = %d %q", rec.Code, rec.Body.String())
	}
	if a, _ := st.GetAgent(ctx, "ag-old"); a.UpdateTarget != "0.2.0" {
		t.Fatalf("stored target = %q", a.UpdateTarget)
	}
	rows := decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
	if rows[0]["update_target"] != "0.2.0" || rows[0]["update_available"] != true || rows[0]["latest_version"] != "0.2.0" || rows[0]["health"] == nil || len(rows[0]) != 12 {
		t.Fatalf("agent row = %#v", rows[0])
	}
	rec = agentUpdateReq(h, http.MethodDelete, "/api/agents/ag-old/update", true)
	if rec.Code != http.StatusNoContent || rec.Body.Len() != 0 {
		t.Fatalf("DELETE = %d %q", rec.Code, rec.Body.String())
	}
	if a, _ := st.GetAgent(ctx, "ag-old"); a.UpdateTarget != "" {
		t.Fatalf("target after DELETE = %q", a.UpdateTarget)
	}
	rows = decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
	if rows[0]["update_target"] != "" {
		t.Fatalf("update_target after DELETE = %#v", rows[0]["update_target"])
	}
}

func TestAgentUpdateRejections(t *testing.T) {
	h, st := newTestHandlerWithVersion(t, "0.2.0")
	ctx := context.Background()
	for id, v := range map[string]string{"ag-same": "0.2.0", "ag-new": "0.3.0", "ag-dev": "dev"} {
		if err := st.UpsertAgent(ctx, id, "i-"+id, v, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	rec := agentUpdateReq(h, http.MethodPost, "/api/agents/nope/update", true)
	if rec.Code != http.StatusNotFound {
		t.Fatalf("unknown agent = %d %q", rec.Code, rec.Body.String())
	}
	for _, id := range []string{"ag-same", "ag-new", "ag-dev"} {
		rec = agentUpdateReq(h, http.MethodPost, "/api/agents/"+id+"/update", true)
		if rec.Code != http.StatusConflict || strings.TrimSpace(rec.Body.String()) != `{"error":"agent is up to date"}` {
			t.Fatalf("%s = %d %q", id, rec.Code, rec.Body.String())
		}
		if a, _ := st.GetAgent(ctx, id); a.UpdateTarget != "" {
			t.Fatalf("%s target set to %q despite 409", id, a.UpdateTarget)
		}
	}
	if rec = agentUpdateReq(h, http.MethodGet, "/api/agents/ag-same/update", true); rec.Code != http.StatusMethodNotAllowed {
		t.Fatalf("GET = %d", rec.Code)
	}
}

func TestAgentUpdateRequiresAdminToken(t *testing.T) {
	h, st := newTestHandlerWithVersion(t, "0.2.0")
	if err := st.UpsertAgent(context.Background(), "ag-old", "i1", "0.1.0", time.Now()); err != nil {
		t.Fatal(err)
	}
	for _, m := range []string{http.MethodPost, http.MethodDelete} {
		rec := agentUpdateReq(h, m, "/api/agents/ag-old/update", false)
		if rec.Code != http.StatusUnauthorized {
			t.Fatalf("%s = %d", m, rec.Code)
		}
	}
	if a, _ := st.GetAgent(context.Background(), "ag-old"); a.UpdateTarget != "" {
		t.Fatalf("unauthenticated request set target %q", a.UpdateTarget)
	}
}

// TestAgentUpdateTargetsServedVersion: the target is the served file's version,
// never the control plane's own, and an unknown served version is a 409.
func TestAgentUpdateTargetsServedVersion(t *testing.T) {
	prev := version.Version
	version.Version = "0.9.0"
	t.Cleanup(func() { version.Version = prev })
	for _, tc := range []struct {
		name, served string
		code         int
		body         string
	}{
		{"served newer than build", "0.3.0", http.StatusAccepted, `{"agent_id":"ag","target_version":"0.3.0"}`},
		{"served unknown", "", http.StatusConflict, `{"error":"agent is up to date"}`},
		{"served equal to agent", "0.1.0", http.StatusConflict, `{"error":"agent is up to date"}`},
		{"served older than agent", "0.0.5", http.StatusConflict, `{"error":"agent is up to date"}`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			h, st := newTestHandler(t, api.WithServedVersion(func(context.Context) string { return tc.served }))
			if err := st.UpsertAgent(context.Background(), "ag", "i1", "0.1.0", time.Now()); err != nil {
				t.Fatal(err)
			}
			rec := agentUpdateReq(h, http.MethodPost, "/api/agents/ag/update", true)
			if rec.Code != tc.code || strings.TrimSpace(rec.Body.String()) != tc.body {
				t.Fatalf("POST = %d %q", rec.Code, rec.Body.String())
			}
			a, _ := st.GetAgent(context.Background(), "ag")
			want := ""
			if tc.code == http.StatusAccepted {
				want = tc.served
			}
			if a.UpdateTarget != want {
				t.Fatalf("stored target = %q, want %q", a.UpdateTarget, want)
			}
		})
	}
}

func TestAgentUpdateWithoutServedVersionSourceIs409(t *testing.T) {
	h, st := newTestHandler(t)
	if err := st.UpsertAgent(context.Background(), "ag", "i1", "0.1.0", time.Now()); err != nil {
		t.Fatal(err)
	}
	if rec := agentUpdateReq(h, http.MethodPost, "/api/agents/ag/update", true); rec.Code != http.StatusConflict {
		t.Fatalf("POST = %d", rec.Code)
	}
}
