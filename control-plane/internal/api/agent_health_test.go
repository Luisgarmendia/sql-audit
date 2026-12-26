package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/factory"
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
	if notice, ok := audit["notice"]; !ok || notice != "" {
		t.Fatalf("audit notice = %#v (present %v), want empty string always present", notice, ok)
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

func TestAgentsHealthNotice(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "ag", "i", "1.0", now); err != nil {
		t.Fatal(err)
	}
	notice := "1 registro de auditoría ilegible en el archivo"
	code := int32(33224)
	if err := st.ReplaceAgentAuditHealth(ctx, "ag", []store.AuditHealth{
		{Path: "notice", Enabled: boolp(true), StatusDesc: strp("STARTED"), Notice: notice},
		{Path: "both", Enabled: boolp(true), StatusDesc: strp("STARTED"), Notice: "aviso de lectura", LastErrorCode: &code, LastErrorMessage: strp("missing")},
		{Path: "error", Enabled: boolp(true), StatusDesc: strp("STARTED"), LastErrorMessage: strp("boom")},
	}, now); err != nil {
		t.Fatal(err)
	}
	rows := decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
	hl := agentByID(t, rows, "ag")["health"].(map[string]any)
	audits := map[string]map[string]any{}
	for _, a := range hl["audits"].([]any) {
		m := a.(map[string]any)
		audits[m["path"].(string)] = m
	}
	if got := audits["notice"]; got["notice"] != notice || got["last_error"] != nil {
		t.Fatalf("notice audit = %#v, want notice separated from last_error", got)
	}
	if got := audits["both"]; got["notice"] != "aviso de lectura" || got["last_error"] == nil {
		t.Fatalf("combined audit = %#v, want both notice and last_error", got)
	}
	if got := audits["error"]; got["notice"] != "" || got["last_error"] == nil {
		t.Fatalf("error audit = %#v, want empty notice and last_error", got)
	}
	reasons := map[string]map[string]any{}
	for _, r := range hl["reasons"].([]any) {
		m := r.(map[string]any)
		reasons[m["code"].(string)] = m
	}
	if hl["status"] != "critical" {
		t.Fatalf("status = %q, want critical from real read_error", hl["status"])
	}
	if r := reasons["audit_notice"]; r == nil || r["message"] != "Aviso de lectura de auditoría: "+notice || r["path"] != "notice" {
		t.Fatalf("audit_notice reason = %#v, want localized notice for the notice path", reasons["audit_notice"])
	}
	if r := reasons["read_error"]; r == nil || r["message"] == "" {
		t.Fatalf("read_error reason = %#v, want real error reason kept", reasons["read_error"])
	}
	foundReadError := false
	for _, r := range hl["reasons"].([]any) {
		m := r.(map[string]any)
		if m["code"] == "read_error" && m["path"] == "both" {
			foundReadError = true
		}
	}
	if !foundReadError {
		t.Fatalf("reasons = %#v, want read_error for the combined path", hl["reasons"])
	}
}

func TestAgentsHealthReadingModeInAPI(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "ag", "i", "1.0", now); err != nil {
		t.Fatal(err)
	}
	if err := st.ReplaceAgentAuditHealth(ctx, "ag", []store.AuditHealth{
		{Path: "p", Enabled: boolp(true), StatusDesc: strp("STARTED"), ReadingMode: store.ReadingModeWholePattern},
		{Path: "q", Enabled: boolp(true), StatusDesc: strp("STARTED")},
	}, now); err != nil {
		t.Fatal(err)
	}
	rows := decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
	hl := agentByID(t, rows, "ag")["health"].(map[string]any)
	audits := hl["audits"].([]any)
	byPath := map[string]map[string]any{}
	for _, a := range audits {
		m := a.(map[string]any)
		byPath[m["path"].(string)] = m
	}
	if got, ok := byPath["p"]["reading_mode"]; !ok || got != "whole_pattern" {
		t.Fatalf("p reading_mode = %#v (present %v), want whole_pattern", got, ok)
	}
	if got, ok := byPath["q"]["reading_mode"]; !ok || got != "" {
		t.Fatalf("q reading_mode = %#v (present %v), want empty string", got, ok)
	}
	found := false
	for _, r := range hl["reasons"].([]any) {
		m := r.(map[string]any)
		if m["code"] == "reading_degraded" {
			found = m["path"] == "p" && m["message"] != ""
		}
	}
	if !found || hl["status"] != "warn" {
		t.Fatalf("health = %#v", hl)
	}
}

func sameTime(v any, want time.Time) bool {
	s, _ := v.(string)
	got, err := time.Parse(time.RFC3339Nano, s)
	return err == nil && got.Equal(want)
}

func TestAgentsHealthDriftAndFollowedCoverage(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	for _, id := range []string{"drifted", "clean", "old"} {
		if err := st.UpsertAgent(ctx, id, "i-"+id, "1.0", now); err != nil {
			t.Fatal(err)
		}
		if err := st.ReplaceAgentAuditHealth(ctx, id, []store.AuditHealth{{Path: "p", Enabled: boolp(true), StatusDesc: strp("STARTED")}}, now); err != nil {
			t.Fatal(err)
		}
	}
	cats, err := st.ListInstanceCategories(ctx)
	if err != nil {
		t.Fatal(err)
	}
	groups := func(inst string) []string {
		return factory.ExpectedServerGroups(cats[inst], 0).Required
	}
	xp := store.DatabaseSpec{Database: "master", Name: "SqlAuditPlatform_DB", Enabled: true,
		Details: []store.SpecDetail{{ActionName: "EXECUTE", Class: "OBJECT", Schema: "sys", Object: "xp_cmdshell"}}}
	state := func(inst string, enabled bool, extra ...store.DatabaseSpec) store.SpecState {
		return store.SpecState{
			ServerSpecs:   []store.ServerSpec{{Name: "SqlAuditPlatform_Server", Enabled: enabled, ActionGroups: groups(inst)}},
			DatabaseSpecs: append([]store.DatabaseSpec{xp}, extra...),
		}
	}
	evo := store.DatabaseSpec{Database: "evodb", Name: "SqlAuditPlatform_evodb", Enabled: true, Details: []store.SpecDetail{
		{ActionName: "SELECT", Class: "OBJECT", Schema: "dbo", Object: "orders"},
		{ActionName: "UPDATE", Class: "SCHEMA", Schema: "sales"},
	}}
	if err := st.ReplaceAgentSpecState(ctx, "drifted", state("i-drifted", false, evo), now); err != nil {
		t.Fatal(err)
	}
	if err := st.ReplaceAgentSpecState(ctx, "clean", state("i-clean", true, evo), now); err != nil {
		t.Fatal(err)
	}
	// Coverage comes from stored events since the follow, not from a platform
	// database audit specification: the evo details above cover nothing.
	followedAt := now.Add(-time.Hour)
	follow := func(ft store.FollowedTable) {
		t.Helper()
		ft.CreatedAt, ft.UpdatedAt = followedAt, followedAt
		if _, err := st.UpsertFollowedTable(ctx, ft); err != nil {
			t.Fatal(err)
		}
	}
	for _, f := range []struct {
		schema, name, kind string
	}{
		{"dbo", "orders", "table"}, {"sales", "customers", "table"}, {"dbo", "other", "table"},
		{"dbo", "sp_orders", "procedure"},
	} {
		follow(store.FollowedTable{InstanceID: "i-clean", DatabaseName: "evodb",
			SchemaName: f.schema, TableName: f.name, ObjectType: f.kind})
	}
	follow(store.FollowedTable{InstanceID: "i-old", DatabaseName: "evodb", SchemaName: "dbo", TableName: "t"})
	seedEvent := func(id, instance, object, action string, at time.Time, seq uint64) {
		t.Helper()
		db, obj := "evodb", object
		if err := st.Insert(ctx, store.Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance,
			DatabaseName: &db, Engine: "sqlserver", Category: "dml", Action: action, Principal: "sa",
			ObjectName: &obj, Success: true, Severity: "info", SessionID: "sess", SequenceNo: seq, Raw: `{}`}); err != nil {
			t.Fatal(err)
		}
	}
	seedEvent("cov-orders", "i-clean", "dbo.orders", "SELECT", now.Add(-time.Minute), 1)
	seedEvent("cov-proc", "i-clean", "dbo.sp_orders", "EXECUTE", now.Add(-time.Minute), 2)
	// An event before the follow does not cover the object.
	seedEvent("cov-before", "i-clean", "dbo.other", "SELECT", followedAt.Add(-time.Second), 3)

	rows := decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
	hl := func(id string) map[string]any { return agentByID(t, rows, id)["health"].(map[string]any) }

	d := hl("drifted")
	reasons := d["reasons"].([]any)
	if d["status"] != "critical" || len(reasons) != 1 || reasons[0].(map[string]any)["code"] != "audit_drift" ||
		reasons[0].(map[string]any)["message"] != "La especificación SqlAuditPlatform_Server está deshabilitada" {
		t.Fatalf("drifted health = %#v", d)
	}
	if hl("clean")["status"] != "ok" || len(hl("clean")["reasons"].([]any)) != 0 {
		t.Fatalf("clean health = %#v", hl("clean"))
	}
	// An agent that never sent spec state has no drift reason, but its followed
	// objects still report coverage from stored events.
	old := hl("old")
	if old["status"] != "ok" || len(old["reasons"].([]any)) != 0 || len(old["followed_coverage"].([]any)) != 1 {
		t.Fatalf("old health = %#v", old)
	}
	if m := old["followed_coverage"].([]any)[0].(map[string]any); m["instance"] != "i-old" ||
		m["table"] != "t" || m["covered_by_spec"] != false {
		t.Fatalf("old coverage item = %#v, want pending", m)
	}

	cov := map[string]bool{}
	for _, c := range hl("clean")["followed_coverage"].([]any) {
		m := c.(map[string]any)
		if m["instance"] != "i-clean" || m["database"] != "evodb" {
			t.Fatalf("coverage item = %#v", m)
		}
		cov[m["schema"].(string)+"."+m["table"].(string)] = m["covered_by_spec"].(bool)
	}
	want := map[string]bool{"dbo.orders": true, "dbo.sp_orders": true, "sales.customers": false, "dbo.other": false}
	if len(cov) != len(want) {
		t.Fatalf("coverage = %v, want %v", cov, want)
	}
	for key, w := range want {
		if cov[key] != w {
			t.Fatalf("coverage = %v, want %v", cov, want)
		}
	}

	var ov map[string]any
	if err := json.Unmarshal(get(t, h, "/api/overview").Body.Bytes(), &ov); err != nil {
		t.Fatal(err)
	}
	ah := ov["agents_health"].(map[string]any)
	if ah["critical"] != float64(1) || ah["warn"] != float64(0) {
		t.Fatalf("agents_health = %#v", ah)
	}
}

func TestAgentsHealthTruncatedStateHidesMissingButKeepsEventCoverage(t *testing.T) {
	ctx := context.Background()
	h, st := newTestHandler(t)
	now := time.Now().UTC()
	if err := st.UpsertAgent(ctx, "trunc", "i-trunc", "1.0", now); err != nil {
		t.Fatal(err)
	}
	if err := st.ReplaceAgentAuditHealth(ctx, "trunc", []store.AuditHealth{{Path: "p", Enabled: boolp(true), StatusDesc: strp("STARTED")}}, now); err != nil {
		t.Fatal(err)
	}
	followedAt := now.Add(-time.Hour)
	if _, err := st.UpsertFollowedTable(ctx, store.FollowedTable{InstanceID: "i-trunc", DatabaseName: "evodb",
		SchemaName: "dbo", TableName: "orders", CreatedAt: followedAt, UpdatedAt: followedAt}); err != nil {
		t.Fatal(err)
	}
	db, obj := "evodb", "dbo.orders"
	if err := st.Insert(ctx, store.Event{ID: "trunc-hit", OccurredAt: now.Add(-time.Minute), ReceivedAt: now.Add(-time.Minute),
		InstanceID: "i-trunc", DatabaseName: &db, Engine: "sqlserver", Category: "dml", Action: "EXECUTE", Principal: "sa",
		ObjectName: &obj, Success: true, Severity: "info", SessionID: "sess", SequenceNo: 1, Raw: `{}`}); err != nil {
		t.Fatal(err)
	}
	other := store.DatabaseSpec{Database: "evodb", Name: "SqlAuditPlatform_evodb", Enabled: true}
	if err := st.ReplaceAgentSpecState(ctx, "trunc", store.SpecState{DatabaseSpecs: []store.DatabaseSpec{other}, Truncated: true}, now); err != nil {
		t.Fatal(err)
	}
	rows := decodeObjects(t, get(t, h, "/api/agents").Body.Bytes())
	hl := agentByID(t, rows, "trunc")["health"].(map[string]any)
	if hl["status"] != "ok" || len(hl["reasons"].([]any)) != 0 {
		t.Fatalf("truncated health = %#v", hl)
	}
	cov := hl["followed_coverage"].([]any)
	if len(cov) != 1 || cov[0].(map[string]any)["covered_by_spec"] != true {
		t.Fatalf("truncated coverage = %#v, want event-based coverage kept", cov)
	}
}
