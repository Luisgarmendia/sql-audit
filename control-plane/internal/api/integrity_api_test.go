package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

func jsonMap(t *testing.T, body []byte) map[string]any {
	t.Helper()
	var out map[string]any
	if err := json.Unmarshal(body, &out); err != nil {
		t.Fatalf("decode %s: %v", body, err)
	}
	return out
}

func fileEvent(id, inst, file string, received time.Time, seq uint64) store.Event {
	raw := `{"file_name":"` + file + `"}`
	return store.Event{ID: id, OccurredAt: received, ReceivedAt: received, InstanceID: inst,
		DatabaseName: strPtr("db"), Engine: "sql_server", Category: "dml", Action: "SELECT",
		Principal: "sa", Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: raw}
}

func TestIntegrityReconciliation(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	if err := st.UpsertAgent(ctx, "ag1", "i1", "1.0", base); err != nil {
		t.Fatal(err)
	}
	if err := st.SetAgentRuntime(ctx, "ag1", store.AgentRuntime{StartedAt: base}); err != nil {
		t.Fatal(err)
	}
	if err := st.ReplaceAgentFileCounts(ctx, "i1", []store.FileCount{
		{FileName: "a.sqlaudit", RowsDelivered: 2},
		{FileName: "b.sqlaudit", RowsDelivered: 2},
	}, base.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	for _, e := range []store.Event{
		fileEvent("e1", "i1", "a.sqlaudit", base.Add(time.Minute), 1),
		fileEvent("e2", "i1", "a.sqlaudit", base.Add(2*time.Minute), 2),
		fileEvent("old", "i1", "a.sqlaudit", base.Add(-time.Hour), 3), // before agent start
		fileEvent("e3", "i1", "b.sqlaudit", base.Add(3*time.Minute), 4),
		fileEvent("other", "i1", "c.sqlaudit", base.Add(3*time.Minute), 5),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	rec := get(t, h, "/api/integrity/reconciliation?instance_id=i1")
	if rec.Code != http.StatusOK {
		t.Fatalf("reconciliation = %d %s", rec.Code, rec.Body)
	}
	body := jsonMap(t, rec.Body.Bytes())
	if body["instance_id"] != "i1" || body["started_at"] == nil {
		t.Fatalf("body = %#v", body)
	}
	rows := body["rows"].([]any)
	if len(rows) != 2 {
		t.Fatalf("rows = %#v, want 2 reported files", rows)
	}
	a := rows[0].(map[string]any)
	if a["file_name"] != "a.sqlaudit" || a["delivered"] != float64(2) || a["stored"] != float64(2) || a["difference"] != float64(0) {
		t.Fatalf("row a = %#v", a)
	}
	b := rows[1].(map[string]any)
	if b["file_name"] != "b.sqlaudit" || b["delivered"] != float64(2) || b["stored"] != float64(1) || b["difference"] != float64(-1) {
		t.Fatalf("row b = %#v", b)
	}
	sum := body["summary"].(map[string]any)
	if sum["files"] != float64(2) || sum["delivered"] != float64(4) || sum["stored"] != float64(3) || sum["ok"] != false {
		t.Fatalf("summary = %#v", sum)
	}

	// Missing instance_id is 400; viewers may read.
	missing := get(t, h, "/api/integrity/reconciliation")
	if missing.Code != http.StatusBadRequest || !strings.Contains(missing.Body.String(), "instance_id") {
		t.Fatalf("missing instance = %d %s", missing.Code, missing.Body)
	}
	vt := viewerToken(t, st)
	view := doAuth(h, "GET", "/api/integrity/reconciliation?instance_id=i1", "", "Bearer "+vt)
	if view.Code != http.StatusOK {
		t.Fatalf("viewer reconciliation = %d %s", view.Code, view.Body)
	}

	// Without a reported agent start, all stored events of the file count.
	if err := st.ReplaceAgentFileCounts(ctx, "i2", []store.FileCount{{FileName: "a.sqlaudit", RowsDelivered: 1}}, base); err != nil {
		t.Fatal(err)
	}
	if err := st.Insert(ctx, fileEvent("i2a", "i2", "a.sqlaudit", base.Add(-2*time.Hour), 1)); err != nil {
		t.Fatal(err)
	}
	rec = get(t, h, "/api/integrity/reconciliation?instance_id=i2")
	body = jsonMap(t, rec.Body.Bytes())
	rows = body["rows"].([]any)
	if rec.Code != http.StatusOK || body["started_at"] != nil || len(rows) != 1 ||
		rows[0].(map[string]any)["stored"] != float64(1) || rows[0].(map[string]any)["difference"] != float64(0) {
		t.Fatalf("fallback reconciliation = %d %#v", rec.Code, body)
	}
}

func TestIntegritySealsExportVerifyAndPolicy(t *testing.T) {
	ctx := context.Background()
	currentHour := time.Now().UTC().Truncate(time.Hour)
	clockNow := currentHour.Add(30 * time.Minute)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return clockNow }))
	h1 := currentHour.Add(-2 * time.Hour)
	h2 := currentHour.Add(-time.Hour)
	for _, e := range []store.Event{
		fileEvent("e1", "i1", "a.sqlaudit", h1.Add(10*time.Minute), 1),
		fileEvent("e2", "i1", "a.sqlaudit", h2.Add(10*time.Minute), 2),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	// Sealing is admin only.
	vt := viewerToken(t, st)
	if w := doAuth(h, "POST", "/api/integrity/seal", `{"instance_id":"i1"}`, "Bearer "+vt); w.Code != http.StatusForbidden {
		t.Fatalf("viewer seal = %d %s, want 403", w.Code, w.Body)
	}
	// Missing ranges or current open hour are rejected.
	for _, body := range []string{
		`{"instance_id":"i1","from":"` + currentHour.Format(time.RFC3339) + `","to":"` + currentHour.Add(time.Hour).Format(time.RFC3339) + `"}`,
		`{"instance_id":"i1","from":"` + currentHour.Add(-time.Hour).Format(time.RFC3339) + `","to":"` + clockNow.Format(time.RFC3339) + `"}`,
		`{"instance_id":"i1","from":"` + currentHour.Add(-90*time.Minute).Format(time.RFC3339) + `","to":"` + currentHour.Add(-time.Hour).Format(time.RFC3339) + `"}`,
	} {
		if w := doAuth(h, "POST", "/api/integrity/seal", body, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
			t.Fatalf("invalid seal body %s = %d %s, want 400", body, w.Code, w.Body)
		}
	}

	w := doAuth(h, "POST", "/api/integrity/seal", `{"instance_id":"i1"}`, "Bearer "+testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("seal = %d %s", w.Code, w.Body)
	}
	if body := jsonMap(t, w.Body.Bytes()); body["created"] != float64(2) {
		t.Fatalf("seal body = %#v, want created 2", body)
	}
	w = doAuth(h, "POST", "/api/integrity/seal", `{"instance_id":"i1"}`, "Bearer "+testAdminToken)
	if body := jsonMap(t, w.Body.Bytes()); w.Code != http.StatusOK || body["created"] != float64(0) {
		t.Fatalf("repeat seal = %d %#v, want created 0", w.Code, body)
	}

	// List and export JSON as viewer.
	w = doAuth(h, "GET", "/api/integrity/seals?instance_id=i1&format=json", "", "Bearer "+vt)
	if w.Code != http.StatusOK {
		t.Fatalf("seals = %d %s", w.Code, w.Body)
	}
	var seals []map[string]any
	if err := json.Unmarshal(w.Body.Bytes(), &seals); err != nil {
		t.Fatalf("decode seals %s: %v", w.Body, err)
	}
	if len(seals) != 2 {
		t.Fatalf("seals = %#v, want 2", seals)
	}
	for _, field := range []string{"id", "instance_id", "period_start", "period_end", "event_count", "prev_hash", "hash", "created_at"} {
		if _, ok := seals[0][field]; !ok {
			t.Fatalf("seal misses %q: %#v", field, seals[0])
		}
	}
	if seals[1]["prev_hash"] != seals[0]["hash"] || len(seals[0]["hash"].(string)) != 64 {
		t.Fatalf("seal chain fields = %#v", seals)
	}
	if w := doAuth(h, "GET", "/api/integrity/seals?instance_id=i1&format=csv", "", "Bearer "+vt); w.Code != http.StatusBadRequest {
		t.Fatalf("bad format = %d %s, want 400", w.Code, w.Body)
	}
	// Filtering by from/to returns only the requested closed hours.
	fromStr := h2.Format(time.RFC3339)
	toStr := currentHour.Format(time.RFC3339)
	w = doAuth(h, "GET", "/api/integrity/seals?instance_id=i1&from="+fromStr+"&to="+toStr, "", "Bearer "+vt)
	if err := json.Unmarshal(w.Body.Bytes(), &seals); err != nil || len(seals) != 1 || seals[0]["period_start"] == nil {
		t.Fatalf("filtered seals = %d %s", w.Code, w.Body)
	}

	// Verify as viewer, valid before tampering; missing instance_id is 400.
	w = doAuth(h, "GET", "/api/integrity/verify?instance_id=i1", "", "Bearer "+vt)
	if w.Code != http.StatusOK {
		t.Fatalf("verify = %d %s", w.Code, w.Body)
	}
	v := jsonMap(t, w.Body.Bytes())
	if v["valid"] != true || v["checked"] != float64(2) || len(v["mismatches"].([]any)) != 0 {
		t.Fatalf("verify body = %#v", v)
	}
	if w := doAuth(h, "GET", "/api/integrity/verify", "", "Bearer "+vt); w.Code != http.StatusBadRequest {
		t.Fatalf("verify without instance_id = %d %s, want 400", w.Code, w.Body)
	}

	// An event added to a sealed hour makes verification fail with a mismatch.
	if err := st.Insert(ctx, fileEvent("e3", "i1", "a.sqlaudit", h1.Add(20*time.Minute), 3)); err != nil {
		t.Fatal(err)
	}
	w = doAuth(h, "GET", "/api/integrity/verify?instance_id=i1", "", "Bearer "+vt)
	v = jsonMap(t, w.Body.Bytes())
	if w.Code != http.StatusOK || v["valid"] != false || v["checked"] != float64(2) {
		t.Fatalf("verify after add = %d %#v", w.Code, v)
	}
	mismatches := v["mismatches"].([]any)
	if len(mismatches) != 1 {
		t.Fatalf("mismatches = %#v, want 1", mismatches)
	}
	m := mismatches[0].(map[string]any)
	if m["reason"] != "event_count_mismatch" || m["period_start"] == nil || m["period_end"] == nil {
		t.Fatalf("mismatch = %#v", m)
	}
}

func TestAgentsHealthNewReasonsInAPI(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "ag", "i-ag", "1.0", now); err != nil {
		t.Fatal(err)
	}
	newest := now.Add(-6 * time.Hour)
	degraded := "2 de 5 reglas aplican; reintento en 10 min"
	oldest := now.Add(-10 * time.Hour).UnixMilli()
	if err := st.ReplaceAgentAuditHealth(ctx, "ag", []store.AuditHealth{{
		Path: "p", Enabled: boolp(true), StatusDesc: strp("STARTED"),
		OldestFileUnixMs: i64(oldest), NewestEventAt: &newest, DegradedMessage: strp(degraded),
	}}, now); err != nil {
		t.Fatal(err)
	}
	rec := get(t, h, "/api/agents")
	if rec.Code != http.StatusOK {
		t.Fatalf("agents = %d %s", rec.Code, rec.Body)
	}
	rows := decodeObjects(t, rec.Body.Bytes())
	healthObj := rows[0]["health"].(map[string]any)
	if healthObj["status"] != "warn" {
		t.Fatalf("health = %#v", healthObj)
	}
	reasons := healthObj["reasons"].([]any)
	found := map[string]map[string]any{}
	for _, r := range reasons {
		rm := r.(map[string]any)
		found[rm["code"].(string)] = rm
	}
	if found["exclusions_degraded"]["message"] != degraded || found["coverage_at_risk"] == nil {
		t.Fatalf("reasons = %#v", reasons)
	}
	if !strings.Contains(found["coverage_at_risk"]["message"].(string), "~10.0 h") {
		t.Fatalf("coverage message = %#v", found["coverage_at_risk"])
	}
	audit := healthObj["audits"].([]any)[0].(map[string]any)
	if audit["degraded_message"] != degraded || audit["last_error"] != nil {
		t.Fatalf("audit object = %#v", audit)
	}
}
