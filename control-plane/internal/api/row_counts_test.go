package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

func rowCountEvent(t *testing.T, st *store.Store, id, action, category, db, object, principal, raw string, at time.Time, seq uint64) {
	rowCountEventInstance(t, st, "i1", id, action, category, db, object, principal, raw, at, seq)
}

func rowCountEventInstance(t *testing.T, st *store.Store, instance, id, action, category, db, object, principal, raw string, at time.Time, seq uint64) {
	t.Helper()
	var dbp, objp *string
	if db != "" {
		dbp = &db
	}
	if object != "" {
		objp = &object
	}
	e := store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance, DatabaseName: dbp,
		Engine: "sql_server", Category: category, Action: action, Principal: principal,
		ObjectName: objp, Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: raw,
	}
	if err := st.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
}

func TestRowCountsToggleListAndScript(t *testing.T) {
	clock := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	h, st := newTestHandler(t, withClock(clock))
	ctx := context.Background()
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i1", Name: "one", Engine: "sqlserver", Categories: "login,dml"}); err != nil {
		t.Fatal(err)
	}
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i2", Name: "two", Engine: "sqlserver", Categories: "login"}); err != nil {
		t.Fatal(err)
	}

	// enabling requires dml and changes nothing when rejected
	w := alarmReq(h, "PUT", "/api/row-counts", `{"instance_id":"i2","database_name":"App","enabled":true}`)
	if w.Code != http.StatusConflict && w.Code != http.StatusBadRequest {
		t.Fatalf("enable without dml = %d %s", w.Code, w.Body)
	}
	if !strings.Contains(strings.ToLower(w.Body.String()), "dml") {
		t.Errorf("missing-dml error does not name dml: %s", w.Body)
	}
	var dmlErr struct {
		Error string `json:"error"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &dmlErr); err != nil {
		t.Fatalf("decode missing-dml body %s: %v", w.Body, err)
	}
	if dmlErr.Error != "dml category is required before enabling row counts: enable dml first" {
		t.Errorf("missing-dml error = %q, want the documented exact message", dmlErr.Error)
	}
	inst2, _ := st.GetInstance(ctx, "i2")
	if inst2.Categories != "login" {
		t.Errorf("rejected enable changed categories: %q", inst2.Categories)
	}
	if w := alarmReq(h, "GET", "/api/row-counts", ""); strings.Contains(w.Body.String(), `"i2"`) {
		t.Errorf("rejected enable stored a row: %s", w.Body)
	}

	w = alarmReq(h, "PUT", "/api/row-counts", `{"instance_id":"i1","database_name":"App","enabled":true}`)
	if w.Code != http.StatusOK {
		t.Fatalf("enable = %d %s", w.Code, w.Body)
	}
	var put struct {
		InstanceID    string   `json:"instance_id"`
		DatabaseName  string   `json:"database_name"`
		Enabled       bool     `json:"enabled"`
		EnabledAt     string   `json:"enabled_at"`
		ScriptApplied bool     `json:"script_applied"`
		LastBatchAt   *string  `json:"last_batch_at"`
		Categories    []string `json:"categories"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &put); err != nil {
		t.Fatal(err)
	}
	if put.InstanceID != "i1" || put.DatabaseName != "App" || !put.Enabled || put.EnabledAt == "" || put.ScriptApplied || put.LastBatchAt != nil {
		t.Errorf("put response = %+v", put)
	}
	if strings.Join(put.Categories, ",") != "login,dml,admin" {
		t.Errorf("categories = %v, want admin added and kept", put.Categories)
	}
	inst, _ := st.GetInstance(ctx, "i1")
	if inst.Categories != "login,dml,admin" {
		t.Errorf("stored categories = %q", inst.Categories)
	}

	// viewer reads, cannot write
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", clock)
	if w := bearerReq(h, "GET", "/api/row-counts", "", viewer); w.Code != http.StatusOK {
		t.Errorf("viewer GET = %d %s", w.Code, w.Body)
	}
	if w := bearerReq(h, "PUT", "/api/row-counts", `{"instance_id":"i1","database_name":"App","enabled":false}`, viewer); w.Code != http.StatusForbidden {
		t.Errorf("viewer PUT = %d, want 403", w.Code)
	}

	// script endpoint: admin only, exact working recipe
	w = alarmReq(h, "GET", "/api/row-counts/script?instance_id=i1&database_name=App", "")
	if w.Code != http.StatusOK || w.Header().Get("Content-Type") != "text/plain; charset=utf-8" {
		t.Fatalf("script = %d ct=%q %s", w.Code, w.Header().Get("Content-Type"), w.Body)
	}
	script := w.Body.String()
	for _, want := range []string{
		"USE [App]", "SqlAuditPlatform", "SqlAuditPlatform_DB", "BATCH_COMPLETED_GROUP",
		"WITH (STATE = OFF)", "WITH (STATE = ON)", "THROW 50001", "THROW 50004",
		"sys.database_audit_specifications", "audit_guid",
	} {
		if !strings.Contains(script, want) {
			t.Errorf("script lacks %q:\n%s", want, script)
		}
	}
	if w := bearerReq(h, "GET", "/api/row-counts/script?instance_id=i1&database_name=App", "", viewer); w.Code != http.StatusForbidden {
		t.Errorf("viewer script = %d, want 403", w.Code)
	}
	if w := alarmReq(h, "GET", "/api/row-counts/script?instance_id=nope&database_name=App", ""); w.Code != http.StatusNotFound {
		t.Errorf("unknown instance script = %d", w.Code)
	}
	if w := alarmReq(h, "GET", "/api/row-counts/script?instance_id=i1", ""); w.Code != http.StatusBadRequest {
		t.Errorf("missing database script = %d %s", w.Code, w.Body)
	}

	// script_applied and last_batch_at follow BATCH/RPC_COMPLETED arrival
	at := clock.Add(time.Second)
	rowCountEvent(t, st, "b1", "BATCH_COMPLETED", "admin", "App", "App", "alice",
		`{"affected_rows":3,"response_rows":3,"duration_milliseconds":5}`, at, 1)
	w = alarmReq(h, "GET", "/api/row-counts", "")
	var list struct {
		Items []struct {
			InstanceID    string  `json:"instance_id"`
			DatabaseName  string  `json:"database_name"`
			Enabled       bool    `json:"enabled"`
			EnabledAt     string  `json:"enabled_at"`
			ScriptApplied bool    `json:"script_applied"`
			LastBatchAt   *string `json:"last_batch_at"`
		} `json:"items"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &list); err != nil {
		t.Fatalf("list %s: %v", w.Body, err)
	}
	if len(list.Items) != 1 || list.Items[0].InstanceID != "i1" || list.Items[0].DatabaseName != "App" ||
		!list.Items[0].Enabled || !list.Items[0].ScriptApplied || list.Items[0].LastBatchAt == nil ||
		*list.Items[0].LastBatchAt != at.UTC().Format(time.RFC3339Nano) {
		t.Errorf("list = %s", w.Body)
	}

	// disabling removes the row only and keeps the categories
	w = alarmReq(h, "PUT", "/api/row-counts", `{"instance_id":"i1","database_name":"App","enabled":false}`)
	if w.Code != http.StatusOK || strings.Contains(w.Body.String(), `"enabled":true`) {
		t.Fatalf("disable = %d %s", w.Code, w.Body)
	}
	if w := alarmReq(h, "GET", "/api/row-counts", ""); strings.Contains(w.Body.String(), `"database_name":"App"`) {
		t.Errorf("disable left the row: %s", w.Body)
	}
	inst, _ = st.GetInstance(ctx, "i1")
	if inst.Categories != "login,dml,admin" {
		t.Errorf("disable changed categories: %q", inst.Categories)
	}
}

func linkRaw(conn, file string, offset, seqNum int64, group string, affected, response, duration int64) string {
	m := map[string]any{
		"connection_id":         conn,
		"file_name":             file,
		"audit_file_offset":     offset,
		"sequence_number":       seqNum,
		"affected_rows":         affected,
		"response_rows":         response,
		"duration_milliseconds": duration,
	}
	if group != "" {
		m["sequence_group_id"] = group
	}
	b, _ := json.Marshal(m)
	return string(b)
}

func TestEventListHidesBatchesAndDerivedLink(t *testing.T) {
	clock := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	h, st := newTestHandler(t, withClock(clock))
	ctx := context.Background()
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i1", Name: "one", Engine: "sqlserver", Categories: "dml,admin"}); err != nil {
		t.Fatal(err)
	}
	w := alarmReq(h, "PUT", "/api/row-counts", `{"instance_id":"i1","database_name":"App","enabled":true}`)
	if w.Code != http.StatusOK {
		t.Fatalf("enable = %d %s", w.Code, w.Body)
	}

	base := clock
	// linked batch with two access events touching A then B
	accessRaw1 := linkRaw("c1", "F1", 100, 1, "", 0, 0, 0)
	accessRaw2 := linkRaw("c1", "F1", 110, 2, "", 0, 0, 0)
	batchRaw := linkRaw("c1", "F1", 200, 1, "g1", 5, 7, 1000)
	rowCountEvent(t, st, "a1", "SELECT", "dml", "App", "dbo.A", "alice", accessRaw1, base.Add(10*time.Second), 1)
	rowCountEvent(t, st, "a2", "SELECT", "dml", "App", "dbo.B", "alice", accessRaw2, base.Add(10500*time.Millisecond), 2)
	rowCountEvent(t, st, "b1", "BATCH_COMPLETED", "admin", "App", "App", "alice", batchRaw, base.Add(11*time.Second), 3)

	// another connection: no batch, must never receive c1 numbers
	rowCountEvent(t, st, "a3", "SELECT", "dml", "App", "dbo.C", "bob", linkRaw("c2", "F1", 120, 3, "", 0, 0, 0),
		base.Add(10*time.Second), 4)
	// another batch without an access event, hidden by default
	rowCountEvent(t, st, "rpc1", "RPC_COMPLETED", "dml", "App", "App", "carol",
		linkRaw("c3", "F1", 220, 1, "g2", 1, 2, 100), base.Add(12*time.Second), 5)

	// split batch: two rows share group and each repeats the counts; count once
	split1 := linkRaw("c4", "F1", 300, 1, "g3", 30000, 30000, 500)
	split2 := linkRaw("c4", "F1", 301, 2, "g3", 30000, 30000, 500)
	rowCountEvent(t, st, "a4", "SELECT", "dml", "App", "dbo.D", "dave", linkRaw("c4", "F1", 290, 1, "", 0, 0, 0),
		base.Add(20800*time.Millisecond), 6)
	rowCountEvent(t, st, "b2", "BATCH_COMPLETED", "admin", "App", "App", "dave", split1, base.Add(21*time.Second), 7)
	rowCountEvent(t, st, "b3", "BATCH_COMPLETED", "admin", "App", "App", "dave", split2, base.Add(21*time.Second), 8)

	// ambiguous: two distinct batches share the smallest occurred_at_end
	rowCountEvent(t, st, "a5", "SELECT", "dml", "App", "dbo.E", "erin", `{"connection_id":"c5"}`,
		base.Add(30*time.Second), 9)
	rowCountEvent(t, st, "b4", "BATCH_COMPLETED", "admin", "App", "App", "erin",
		`{"connection_id":"c5","affected_rows":10,"response_rows":10,"duration_milliseconds":2000}`, base.Add(30500*time.Millisecond), 10)
	rowCountEvent(t, st, "b5", "BATCH_COMPLETED", "admin", "App", "App", "erin",
		`{"connection_id":"c5","affected_rows":20,"response_rows":20,"duration_milliseconds":3000}`, base.Add(30500*time.Millisecond), 11)

	// missing: no batch for its connection
	rowCountEvent(t, st, "a6", "SELECT", "dml", "App", "dbo.F", "frank", linkRaw("c6", "F1", 410, 1, "", 0, 0, 0),
		base.Add(40*time.Second), 12)

	// other database without row counts enabled: neither field appears
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i2", Name: "two", Engine: "sqlserver", Categories: "dml,admin"}); err != nil {
		t.Fatal(err)
	}
	rowCountEventInstance(t, st, "i2", "x1", "SELECT", "dml", "Other", "dbo.Z", "alice", linkRaw("c1", "F1", 100, 1, "", 0, 0, 0),
		base.Add(10*time.Second), 20)

	// default list hides batches and totals agree with items
	w = alarmReq(h, "GET", "/api/events?instance=i1&database=App", "")
	if w.Code != http.StatusOK {
		t.Fatalf("events = %d %s", w.Code, w.Body)
	}
	page := decodePage(t, w.Body.Bytes())
	if page.Total != 6 || len(page.Items) != 6 {
		t.Fatalf("default list total=%d items=%d, want 6 (batches hidden): %s", page.Total, len(page.Items), w.Body)
	}
	for _, e := range page.Items {
		if e["action"] == "BATCH_COMPLETED" || e["action"] == "RPC_COMPLETED" {
			t.Errorf("batch row leaked into default list: %v", e)
		}
	}
	byID := map[string]map[string]any{}
	for _, e := range page.Items {
		byID[e["id"].(string)] = e
	}
	if got := byID["a1"]; got["query_rows"] != float64(7) || got["query_ms"] != float64(1000) || got["query_unlinked"] != nil {
		t.Errorf("a1 = %v", got)
	}
	if got := byID["a2"]; got["query_rows"] != float64(7) || got["query_ms"] != float64(1000) {
		t.Errorf("a2 = %v", got)
	}
	if got := byID["a3"]; got["query_unlinked"] != true || got["query_rows"] != nil {
		t.Errorf("another session stole numbers: %v", got)
	}
	if got := byID["a4"]; got["query_rows"] != float64(30000) {
		t.Errorf("split batch counted more than once: %v", got)
	}
	if got := byID["a5"]; got["query_unlinked"] != true || got["query_rows"] != nil {
		t.Errorf("ambiguous should carry no number: %v", got)
	}
	if got := byID["a6"]; got["query_unlinked"] != true {
		t.Errorf("missing = %v", got)
	}

	// other database has neither field
	w = alarmReq(h, "GET", "/api/events?instance=i2&database=Other", "")
	if w.Code != http.StatusOK {
		t.Fatalf("other db events = %d %s", w.Code, w.Body)
	}
	other := decodePage(t, w.Body.Bytes())
	if len(other.Items) != 1 {
		t.Fatalf("other items = %v", other.Items)
	}
	for _, k := range []string{"query_rows", "query_ms", "query_unlinked"} {
		if _, ok := other.Items[0][k]; ok {
			t.Errorf("disabled database event has %s: %v", k, other.Items[0])
		}
	}

	// include_batches=1 shows batch rows and total follows
	w = alarmReq(h, "GET", "/api/events?instance=i1&database=App&include_batches=1", "")
	all := decodePage(t, w.Body.Bytes())
	if all.Total != 12 || len(all.Items) != 12 {
		t.Fatalf("include_batches total=%d items=%d, want 12: %s", all.Total, len(all.Items), w.Body)
	}
	w = alarmReq(h, "GET", "/api/events?include_batches=2", "")
	if w.Code != http.StatusBadRequest {
		t.Errorf("bad include_batches = %d %s", w.Code, w.Body)
	}

	// detail carries query_result with tables in order of access
	w = alarmReq(h, "GET", "/api/events/a1", "")
	if w.Code != http.StatusOK {
		t.Fatalf("detail = %d %s", w.Code, w.Body)
	}
	var detail struct {
		ID          string `json:"id"`
		QueryResult *struct {
			RowsReturned  int64    `json:"rows_returned"`
			RowsAffected  int64    `json:"rows_affected"`
			DurationMs    int64    `json:"duration_ms"`
			Tables        []string `json:"tables"`
			BatchID       string   `json:"batch_id"`
			BatchOccurred string   `json:"batch_occurred_at"`
			Unlinked      string   `json:"unlinked"`
		} `json:"query_result"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &detail); err != nil {
		t.Fatal(err)
	}
	qr := detail.QueryResult
	if qr == nil || qr.RowsReturned != 7 || qr.RowsAffected != 5 || qr.DurationMs != 1000 ||
		strings.Join(qr.Tables, ",") != "dbo.A,dbo.B" || qr.BatchID != "b1" ||
		qr.BatchOccurred != base.Add(11*time.Second).UTC().Format(time.RFC3339Nano) {
		t.Errorf("query_result = %+v", qr)
	}
	w = alarmReq(h, "GET", "/api/events/a5", "")
	if err := json.Unmarshal(w.Body.Bytes(), &detail); err != nil {
		t.Fatal(err)
	}
	if detail.QueryResult == nil || detail.QueryResult.Unlinked != "ambiguous" {
		t.Errorf("ambiguous detail = %s", w.Body)
	}
	w = alarmReq(h, "GET", "/api/events/a6", "")
	if err := json.Unmarshal(w.Body.Bytes(), &detail); err != nil {
		t.Fatal(err)
	}
	if detail.QueryResult == nil || detail.QueryResult.Unlinked != "missing" {
		t.Errorf("missing detail = %s", w.Body)
	}
	w = alarmReq(h, "GET", "/api/events/x1", "")
	if strings.Contains(w.Body.String(), `"query_result"`) {
		t.Errorf("disabled db detail has query_result: %s", w.Body)
	}
}

func TestIncidentEventsHideBatchRows(t *testing.T) {
	clock := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	h, st := newTestHandler(t, withClock(clock))
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "admin", Filter: store.AlarmFilter{Category: "admin"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 3600, NotifyChannel: "log", Enabled: true}, clock)
	if err != nil {
		t.Fatal(err)
	}
	key, _ := store.GroupKey(rule.GroupBy, []string{"alice"})
	inc, err := st.OpenIncident(ctx, rule.ID, key, 1, clock, clock)
	if err != nil {
		t.Fatal(err)
	}
	rowCountEvent(t, st, "b1", "BATCH_COMPLETED", "admin", "App", "App", "alice",
		`{"response_rows":5}`, clock.Add(-10*time.Second), 1)
	rowCountEvent(t, st, "c1", "ALTER_SETTINGS", "admin", "", "", "alice", `{}`, clock.Add(-9*time.Second), 2)

	w := alarmReq(h, "GET", "/api/incidents/"+inc.ID+"/events", "")
	if w.Code != http.StatusOK {
		t.Fatalf("events = %d %s", w.Code, w.Body)
	}
	page := decodePage(t, w.Body.Bytes())
	if page.Total != 1 || len(page.Items) != 1 || page.Items[0]["id"] != "c1" {
		t.Errorf("incident events = %s, want only c1", w.Body)
	}
	w = alarmReq(h, "GET", "/api/incidents/"+inc.ID+"/breakdown", "")
	if b := decode[struct{ Total int }](t, w); b.Total != 1 {
		t.Errorf("breakdown total = %d, want 1: %s", b.Total, w.Body)
	}
}

func TestRowCountsScriptUsesDatabaseQualifiedNames(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i1", Name: "one", Engine: "sqlserver", Categories: "dml"}); err != nil {
		t.Fatal(err)
	}
	w := alarmReq(h, "GET", "/api/row-counts/script?instance_id=i1&database_name="+fmt.Sprintf("%s", "Sales%5Dx"), "")
	if w.Code != http.StatusBadRequest {
		t.Fatalf("bad database identifier = %d %s", w.Code, w.Body)
	}
}

// A list page with a few hundred linked access/batch pairs stays bounded: the
// derived link is computed in one pass per page, not per event query.
func TestEventListDerivedLinkPagePerformance(t *testing.T) {
	clock := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	h, st := newTestHandler(t, withClock(clock))
	ctx := context.Background()
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i1", Name: "one", Engine: "sqlserver", Categories: "dml,admin"}); err != nil {
		t.Fatal(err)
	}
	if w := alarmReq(h, "PUT", "/api/row-counts", `{"instance_id":"i1","database_name":"App","enabled":true}`); w.Code != http.StatusOK {
		t.Fatalf("enable = %d %s", w.Code, w.Body)
	}
	const n = 300
	db := "App"
	var events []store.Event
	for i := range n {
		at := clock.Add(time.Duration(i) * 2 * time.Second)
		aOffset := int64(1000 + i*20)
		events = append(events, store.Event{
			ID: fmt.Sprintf("acc%03d", i), OccurredAt: at, ReceivedAt: at, InstanceID: "i1", DatabaseName: &db,
			Engine: "sql_server", Category: "dml", Action: "SELECT", Principal: "alice",
			ObjectName: strPtr("dbo.T" + fmt.Sprint(i%10)), Success: true, Severity: "info", SessionID: "s",
			SequenceNo: uint64(i*2 + 1), Raw: linkRaw("c1", "F1", aOffset, 1, "", 0, 0, 0),
		})
		batchAt := at.Add(500 * time.Millisecond)
		events = append(events, store.Event{
			ID: fmt.Sprintf("bat%03d", i), OccurredAt: batchAt, ReceivedAt: batchAt, InstanceID: "i1", DatabaseName: &db,
			Engine: "sql_server", Category: "admin", Action: "BATCH_COMPLETED", Principal: "alice",
			ObjectName: &db, Success: true, Severity: "info", SessionID: "s",
			SequenceNo: uint64(i*2 + 2), Raw: linkRaw("c1", "F1", aOffset+10, 1, fmt.Sprintf("g%d", i), 20000, 20000, 1000),
		})
	}
	if _, _, _, err := st.InsertBatch(ctx, events); err != nil {
		t.Fatal(err)
	}
	start := time.Now()
	w := alarmReq(h, "GET", "/api/events?instance=i1&database=App&limit=500", "")
	elapsed := time.Since(start)
	if w.Code != http.StatusOK {
		t.Fatalf("events = %d %s", w.Code, w.Body)
	}
	page := decodePage(t, w.Body.Bytes())
	if page.Total != n || len(page.Items) != n {
		t.Fatalf("page total=%d items=%d, want %d", page.Total, len(page.Items), n)
	}
	linked := 0
	for _, item := range page.Items {
		if item["query_rows"] == float64(20000) {
			linked++
		}
	}
	if linked != n {
		t.Fatalf("linked = %d, want %d", linked, n)
	}
	t.Logf("list page with %d links: %s", n, elapsed)
	if elapsed > 5*time.Second {
		t.Fatalf("list page took %s, want under 5s", elapsed)
	}
}
