package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func i64(v int64) *int64    { return &v }
func strp(v string) *string { return &v }
func boolp(v bool) *bool    { return &v }

func agentByID(t *testing.T, rows []map[string]any, id string) map[string]any {
	t.Helper()
	for _, r := range rows {
		if r["id"] == id {
			return r
		}
	}
	t.Fatalf("agent %s not found in %v", id, rows)
	return nil
}

func TestAgentsHealth(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	for _, id := range []string{"never", "fine", "lagging", "stopped", "stale"} {
		seen := now
		if id == "stale" {
			seen = now.Add(-time.Hour)
		}
		if err := st.UpsertAgent(ctx, id, "i-"+id, "1.0", seen); err != nil {
			t.Fatal(err)
		}
	}
	report := func(id string, a store.AuditHealth) {
		t.Helper()
		if err := st.ReplaceAgentAuditHealth(ctx, id, []store.AuditHealth{a}, now); err != nil {
			t.Fatal(err)
		}
	}
	newest := now.Add(-2 * time.Minute)
	report("fine", store.AuditHealth{Path: "p", AuditName: "A", Enabled: boolp(true), StatusDesc: strp("STARTED"),
		NewestEventAt: &newest, LagSeconds: i64(120), DiskFreeBytes: i64(50 << 30)})
	report("lagging", store.AuditHealth{Path: "p", Enabled: boolp(true), StatusDesc: strp("STARTED"), LagSeconds: i64(1000)})
	report("stopped", store.AuditHealth{Path: "p", Enabled: boolp(true), StatusDesc: strp("STOPPED")})
	report("stale", store.AuditHealth{Path: "p", Enabled: boolp(true), StatusDesc: strp("STARTED"), LagSeconds: i64(99999)})

	rec := get(t, h, "/api/agents")
	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	hl := func(id string) map[string]any {
		t.Helper()
		m, ok := agentByID(t, rows, id)["health"].(map[string]any)
		if !ok {
			t.Fatalf("agent %s has no health object", id)
		}
		return m
	}
	never := hl("never")
	reasons := never["reasons"].([]any)
	if never["status"] != "unknown" || never["reported_at"] != nil || len(never["audits"].([]any)) != 0 ||
		len(reasons) != 1 || reasons[0].(map[string]any)["message"] != "sin datos de salud" {
		t.Fatalf("never reported health = %#v", never)
	}
	fine := hl("fine")
	if fine["status"] != "ok" || len(fine["reasons"].([]any)) != 0 || fine["reported_at"] == nil {
		t.Fatalf("fine health = %#v", fine)
	}
	audit := fine["audits"].([]any)[0].(map[string]any)
	if audit["path"] != "p" || audit["audit_name"] != "A" || audit["enabled"] != true || audit["status_desc"] != "STARTED" ||
		audit["lag_seconds"] != float64(120) || audit["disk_free_bytes"] != float64(50<<30) ||
		!sameTime(audit["newest_event_at"], newest) || audit["disk_total_bytes"] != nil || audit["last_error"] != nil {
		t.Fatalf("audit = %#v", audit)
	}
	lag := hl("lagging")
	r0 := lag["reasons"].([]any)[0].(map[string]any)
	if lag["status"] != "warn" || r0["code"] != "lag" || r0["path"] != "p" || r0["message"] == "" {
		t.Fatalf("lagging health = %#v", lag)
	}
	if s := hl("stopped"); s["status"] != "critical" || s["reasons"].([]any)[0].(map[string]any)["code"] != "audit_stopped" {
		t.Fatalf("stopped health = %#v", s)
	}
	stale := hl("stale")
	sr := stale["reasons"].([]any)[0].(map[string]any)
	if stale["status"] != "critical" || sr["code"] != "agent_offline" || sr["message"] != "Agente sin reportar desde hace 60 min" {
		t.Fatalf("silent agent health = %#v", stale)
	}

	// The overview exposes how many agents need attention.
	var body map[string]any
	ov := get(t, h, "/api/overview")
	if err := json.Unmarshal(ov.Body.Bytes(), &body); err != nil {
		t.Fatal(err)
	}
	sum, ok := body["agents_health"].(map[string]any)
	if !ok || sum["warn"] != float64(1) || sum["critical"] != float64(2) {
		t.Fatalf("agents_health = %#v", body["agents_health"])
	}
}

func TestAgentsHealthLastError(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "ag", "i", "1.0", now); err != nil {
		t.Fatal(err)
	}
	code := int32(33224)
	if err := st.ReplaceAgentAuditHealth(ctx, "ag", []store.AuditHealth{{Path: "p", LastErrorCode: &code, LastErrorMessage: strp("missing")}}, now); err != nil {
		t.Fatal(err)
	}
	rows := decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
	hl := rows[0]["health"].(map[string]any)
	le := hl["audits"].([]any)[0].(map[string]any)["last_error"].(map[string]any)
	if hl["status"] != "critical" || le["code"] != float64(33224) || le["message"] != "missing" {
		t.Fatalf("health = %#v", hl)
	}
}

func sameTime(v any, want time.Time) bool {
	s, _ := v.(string)
	got, err := time.Parse(time.RFC3339Nano, s)
	return err == nil && got.Equal(want)
}
