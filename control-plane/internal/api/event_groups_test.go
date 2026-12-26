package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func egRaw(conn, file string, offset, seqNum int64, group string, affected, response, duration int64, statement string) string {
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
	if statement != "" {
		m["statement"] = statement
	}
	b, _ := json.Marshal(m)
	return string(b)
}

func egSplitRaw(group string, number int, statement string) string {
	m := map[string]any{
		"sequence_group_id": group,
		"sequence_number":   number,
		"statement":         statement,
	}
	b, _ := json.Marshal(m)
	return string(b)
}

type egFixture struct {
	t  *testing.T
	st *store.Store
}

func newEGFix(t *testing.T) (http.Handler, *egFixture) {
	t.Helper()
	h, st := newTestHandler(t)
	return h, &egFixture{t: t, st: st}
}

func (f *egFixture) add(e store.Event) store.Event {
	f.t.Helper()
	if e.InstanceID == "" {
		e.InstanceID = "i1"
	}
	if e.DatabaseName == nil {
		e.DatabaseName = strPtr("App")
	}
	if e.Engine == "" {
		e.Engine = "sql_server"
	}
	if e.Principal == "" {
		e.Principal = "alice"
	}
	if e.Success == false && e.Severity == "" {
		e.Success = true
	}
	if e.Severity == "" {
		e.Severity = "info"
	}
	if e.SessionID == "" {
		e.SessionID = "s1"
	}
	if e.Raw == "" {
		e.Raw = "{}"
	}
	if e.ReceivedAt.IsZero() {
		e.ReceivedAt = e.OccurredAt
	}
	if err := f.st.Insert(context.Background(), e); err != nil {
		f.t.Fatalf("insert %s: %v", e.ID, err)
	}
	return e
}

func egJSON(t *testing.T, h http.Handler, target string) (int, map[string]any) {
	t.Helper()
	rec := get(t, h, target)
	var body map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
		t.Fatalf("decode %s (%d %s): %v", target, rec.Code, rec.Body.String(), err)
	}
	return rec.Code, body
}

func egChildIDs(item map[string]any) []string {
	raw, _ := item["children"].([]any)
	out := make([]string, 0, len(raw))
	for _, v := range raw {
		child, _ := v.(map[string]any)
		id, _ := child["id"].(string)
		out = append(out, id)
	}
	return out
}

func egItems(t *testing.T, body map[string]any) []map[string]any {
	t.Helper()
	raw, ok := body["items"].([]any)
	if !ok {
		t.Fatalf("items missing/not array: %#v", body)
	}
	out := make([]map[string]any, len(raw))
	for i, v := range raw {
		m, ok := v.(map[string]any)
		if !ok {
			t.Fatalf("item %d is not object: %#v", i, v)
		}
		out[i] = m
	}
	return out
}

func egStr(m map[string]any, key string) string {
	v, _ := m[key].(string)
	return v
}

func egInt(m map[string]any, key string) int {
	v, _ := m[key].(float64)
	return int(v)
}

func TestEventsGroupedFlatCompatibilityAndValidation(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	f.add(store.Event{ID: "l1", OccurredAt: base.Add(time.Second), Category: "login", Action: "LOGIN_SUCCESS",
		SequenceNo: 1, Raw: "{}"})
	f.add(store.Event{ID: "s1", OccurredAt: base.Add(2 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.T"), SequenceNo: 2, Raw: egSplitRaw("gs", 1, "SELECT * FROM dbo.T "),
		Statement: strPtr("SELECT * FROM dbo.T ")})
	f.add(store.Event{ID: "s2", OccurredAt: base.Add(2 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.T"), SessionID: "s1", SequenceNo: 3, Raw: egSplitRaw("gs", 2, "WHERE id = 1"),
		Statement: strPtr("WHERE id = 1")})

	// Default and explicit grouped=0 keep the flat contract.
	for _, target := range []string{"/api/events", "/api/events?grouped=0"} {
		rec := get(t, h, target)
		if rec.Code != http.StatusOK {
			t.Fatalf("%s status = %d %s", target, rec.Code, rec.Body)
		}
		page := decodePage(t, rec.Body.Bytes())
		if got := eventIDs(page.Items); !sameStrings(got, []string{"s2", "s1", "l1"}) || page.Total != 3 {
			t.Fatalf("%s flat = %v total %d, want s2,s1,l1 / 3", target, got, page.Total)
		}
		for _, item := range page.Items {
			if _, ok := item["group_id"]; ok {
				t.Errorf("%s flat item leaked group_id: %v", target, item)
			}
			if _, ok := item["split_part"]; !ok {
				t.Errorf("%s flat item lacks split_part: %v", target, item)
			}
		}
	}

	// grouped=1 collapses the split statement into one standalone item.
	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped status = %d body = %#v", code, body)
	}
	items := egItems(t, body)
	if egInt(body, "total") != 2 || len(items) != 2 {
		t.Fatalf("grouped total=%d items=%d, want 2/2: %#v", egInt(body, "total"), len(items), body)
	}
	if egStr(items[0], "id") != "s1" || egInt(items[0], "group_count") != 0 ||
		!strings.Contains(fmt.Sprint(items[0]["statement"]), "SELECT * FROM dbo.T WHERE id = 1") ||
		items[0]["split_part"] != true || egStr(items[0], "group_role") != "standalone" ||
		egStr(items[0], "group_id") != "s1" || egStr(items[0], "group_link") != "missing" {
		t.Fatalf("split group item = %#v", items[0])
	}
	if egStr(items[1], "id") != "l1" || items[1]["split_part"] != false {
		t.Fatalf("standalone item = %#v", items[1])
	}

	// Bad grouped value is rejected without touching state.
	rec := get(t, h, "/api/events?grouped=2")
	if rec.Code != http.StatusBadRequest || !strings.Contains(rec.Body.String(), "grouped must be 0 or 1") {
		t.Fatalf("grouped=2 = %d %s", rec.Code, rec.Body)
	}
	if _, total, _ := f.st.QueryEvents(context.Background(), store.EventFilter{}); total != 3 {
		t.Fatalf("rejected grouped request changed stored events: total %d", total)
	}
}

func TestEventsGroupedSplitStatementDetailPartsAndOffsets(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	part1 := "SELECT * FROM dbo.T WHERE nombre = 'ñ' "
	part2 := "AND id = 1"
	f.add(store.Event{ID: "s1", OccurredAt: base.Add(2 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.T"), SequenceNo: 1, Raw: egSplitRaw("gs", 1, part1), Statement: strPtr(part1)})
	f.add(store.Event{ID: "s2", OccurredAt: base.Add(2 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.T"), SequenceNo: 2, Raw: egSplitRaw("gs", 2, part2), Statement: strPtr(part2)})

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped = %d %#v", code, body)
	}
	items := egItems(t, body)
	if len(items) != 1 || egInt(body, "total") != 1 {
		t.Fatalf("grouped = %#v", body)
	}
	joined := part1 + part2
	if items[0]["split_part"] != true || egStr(items[0], "statement") != joined {
		t.Fatalf("grouped split item = %#v", items[0])
	}

	for _, id := range []string{"s1", "s2"} {
		code, detail := egJSON(t, h, "/api/events/"+id)
		if code != http.StatusOK {
			t.Fatalf("detail %s = %d %#v", id, code, detail)
		}
		if detail["split_part"] != true || egStr(detail, "joined_statement") != joined {
			t.Errorf("detail %s split_part/joined = %#v", id, detail)
		}
		parts, _ := detail["parts"].([]any)
		if len(parts) != 2 {
			t.Fatalf("detail %s parts = %#v", id, parts)
		}
		for i, want := range []string{part1, part2} {
			p, _ := parts[i].(map[string]any)
			offset, length := egInt(p, "offset"), egInt(p, "length")
			if offset < 0 || length != len(want) || offset+length > len(joined) || joined[offset:offset+length] != want {
				t.Errorf("detail %s part %d offset=%d length=%d does not slice %q", id, i, offset, length, want)
			}
			if wantThis := (i == 0) == (id == "s1"); p["is_this"] != wantThis {
				t.Errorf("detail %s part %d is_this = %v", id, i, p["is_this"])
			}
		}
		group, ok := detail["group"].(map[string]any)
		if !ok {
			t.Fatalf("detail %s lacks group object: %#v", id, detail)
		}
		if egStr(group, "group_id") != "s1" || egStr(group, "group_role") != "standalone" ||
			egStr(group, "group_link") != "missing" || egStr(group, "statement") != joined {
			t.Errorf("detail %s group = %#v", id, group)
		}
		if group["split_part"] != true || group["statement_incomplete"] != false {
			t.Errorf("detail %s group split info = %#v", id, group)
		}
	}
}

func TestEventsGroupedSplitIncompletePreserved(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	p1, p3 := "SELECT * FROM ", "WHERE id = 3"
	f.add(store.Event{ID: "s1", OccurredAt: base, Category: "dml", Action: "SELECT", SequenceNo: 1,
		Raw: egSplitRaw("gap", 1, p1), Statement: strPtr(p1)})
	f.add(store.Event{ID: "s3", OccurredAt: base, Category: "dml", Action: "SELECT", SequenceNo: 2,
		Raw: egSplitRaw("gap", 3, p3), Statement: strPtr(p3)})

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped = %d %#v", code, body)
	}
	items := egItems(t, body)
	if len(items) != 1 || items[0]["statement_incomplete"] != true {
		t.Fatalf("grouped missing part item = %#v", items)
	}
	missing, _ := items[0]["missing_parts"].([]any)
	if len(missing) != 1 {
		t.Fatalf("grouped missing_parts = %#v", items[0])
	}
	m, _ := missing[0].(map[string]any)
	if egInt(m, "from") != 2 || egInt(m, "to") != 2 {
		t.Errorf("grouped missing range = %#v", m)
	}
	code, detail := egJSON(t, h, "/api/events/s1")
	if code != http.StatusOK || detail["statement_incomplete"] != true {
		t.Fatalf("detail = %d %#v", code, detail)
	}
	dm, _ := detail["missing_parts"].([]any)
	if len(dm) != 1 {
		t.Fatalf("detail missing_parts = %#v", detail)
	}
	dm0, _ := dm[0].(map[string]any)
	if egInt(dm0, "from") != 2 || egInt(dm0, "to") != 2 || detail["joined_statement"] != p1+p3 {
		t.Errorf("detail incomplete info = %#v", detail)
	}
}

func TestEventsGroupedBatchParentChildrenOrderAndFilters(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	batchStmt := "SELECT * FROM dbo.A; SELECT * FROM dbo.B"
	f.add(store.Event{ID: "b1", OccurredAt: base.Add(10 * time.Second), Category: "admin", Action: "BATCH_COMPLETED",
		ObjectName: strPtr("App"), SequenceNo: 10,
		Raw: egRaw("c1", "F1", 100, 1, "batch1", 5, 5, 10000, batchStmt), Statement: strPtr(batchStmt)})
	f.add(store.Event{ID: "a2", OccurredAt: base.Add(8 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.B"), SequenceNo: 8,
		Raw: egRaw("c1", "F1", 110, 2, "", 0, 0, 0, "SELECT * FROM dbo.B"), Statement: strPtr("SELECT * FROM dbo.B")})
	f.add(store.Event{ID: "a1", OccurredAt: base.Add(2 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.A"), SequenceNo: 7,
		Raw: egRaw("c1", "F1", 105, 1, "", 0, 0, 0, "SELECT * FROM dbo.A"), Statement: strPtr("SELECT * FROM dbo.A")})
	f.add(store.Event{ID: "l1", OccurredAt: base.Add(5 * time.Second), Category: "login", Action: "LOGIN_SUCCESS",
		SequenceNo: 9, Raw: "{}"})

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped = %d %#v", code, body)
	}
	items := egItems(t, body)
	if egInt(body, "total") != 2 || len(items) != 2 {
		t.Fatalf("grouped total=%d items=%d, want 2: %#v", egInt(body, "total"), len(items), items)
	}
	parent := items[0]
	if egStr(parent, "id") != "b1" || egStr(parent, "action") != "BATCH_COMPLETED" ||
		egStr(parent, "group_id") != "b1" || egStr(parent, "group_role") != "parent" ||
		egStr(parent, "group_link") != "linked" || egInt(parent, "group_count") != 2 ||
		egInt(parent, "children_total") != 2 || parent["statement"] != batchStmt {
		t.Fatalf("parent item = %#v", parent)
	}
	if got := egChildIDs(parent); !sameStrings(got, []string{"a1", "a2"}) {
		t.Fatalf("children order = %v, want a1,a2 (chronological)", got)
	}
	children, _ := parent["children"].([]any)
	for i, want := range []struct{ id, stmt string }{{"a1", "SELECT * FROM dbo.A"}, {"a2", "SELECT * FROM dbo.B"}} {
		child, _ := children[i].(map[string]any)
		if egStr(child, "id") != want.id || egStr(child, "statement") != want.stmt ||
			egStr(child, "group_role") != "child" || egStr(child, "group_id") != "b1" ||
			egStr(child, "group_parent_id") != "b1" || egStr(child, "group_link") != "linked" ||
			egStr(child, "category") != "dml" || egStr(child, "action") != "SELECT" ||
			child["split_part"] != false {
			t.Errorf("child %d = %#v", i, child)
		}
	}
	if egStr(items[1], "id") != "l1" || egStr(items[1], "group_role") != "standalone" {
		t.Fatalf("standalone item = %#v", items[1])
	}

	// include_batches=1 keeps the same group and does not duplicate the parent.
	code, body = egJSON(t, h, "/api/events?grouped=1&include_batches=1")
	if code != http.StatusOK {
		t.Fatalf("grouped include_batches = %d %#v", code, body)
	}
	items = egItems(t, body)
	if egInt(body, "total") != 2 || len(items) != 2 || egStr(items[0], "id") != "b1" || egInt(items[0], "group_count") != 2 {
		t.Fatalf("grouped include_batches = %#v", body)
	}

	// A filter matching only the access rows still uses the hidden batch as parent.
	code, body = egJSON(t, h, "/api/events?grouped=1&action=SELECT")
	if code != http.StatusOK {
		t.Fatalf("grouped filter = %d %#v", code, body)
	}
	items = egItems(t, body)
	if egInt(body, "total") != 1 || len(items) != 1 || egStr(items[0], "id") != "b1" || egInt(items[0], "group_count") != 2 {
		t.Fatalf("grouped filter under hidden batch = %#v", body)
	}

	// Detail of a child exposes its group parent and sibling children.
	code, detail := egJSON(t, h, "/api/events/a1")
	if code != http.StatusOK {
		t.Fatalf("detail a1 = %d %#v", code, detail)
	}
	group, _ := detail["group"].(map[string]any)
	if group == nil || egStr(group, "group_role") != "child" || egStr(group, "group_id") != "b1" ||
		egStr(group, "group_parent_id") != "b1" || egStr(group, "group_link") != "linked" ||
		egStr(group, "statement") != batchStmt || egInt(group, "group_count") != 2 ||
		!sameStrings(egChildIDs(group), []string{"a1", "a2"}) {
		t.Fatalf("detail a1 group = %#v", group)
	}
	// Detail of the batch parent exposes its children as well.
	code, detail = egJSON(t, h, "/api/events/b1")
	if code != http.StatusOK {
		t.Fatalf("detail b1 = %d %#v", code, detail)
	}
	group, _ = detail["group"].(map[string]any)
	if group == nil || egStr(group, "group_role") != "parent" || egStr(group, "group_id") != "b1" ||
		egStr(group, "group_link") != "linked" || !sameStrings(egChildIDs(group), []string{"a1", "a2"}) ||
		egStr(group, "statement") != batchStmt {
		t.Fatalf("detail b1 group = %#v", group)
	}
}

func TestEventsGroupedAmbiguousAndMissingNotMerged(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	// Ambiguous: two distinct batches tie on the earliest end for the same connection.
	f.add(store.Event{ID: "aamb", OccurredAt: base.Add(5 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.E"), SequenceNo: 1,
		Raw: egRaw("c5", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.E"), Statement: strPtr("SELECT * FROM dbo.E")})
	f.add(store.Event{ID: "b4", OccurredAt: base.Add(5500 * time.Millisecond), Category: "admin", Action: "BATCH_COMPLETED",
		ObjectName: strPtr("App"), SequenceNo: 2,
		Raw: egRaw("c5", "F1", 110, 1, "", 10, 10, 2000, "SELECT * FROM dbo.Other1"), Statement: strPtr("SELECT * FROM dbo.Other1")})
	f.add(store.Event{ID: "b5", OccurredAt: base.Add(5500 * time.Millisecond), Category: "admin", Action: "BATCH_COMPLETED",
		ObjectName: strPtr("App"), SequenceNo: 3,
		Raw: egRaw("c5", "F1", 120, 1, "", 20, 20, 3000, "SELECT * FROM dbo.Other2"), Statement: strPtr("SELECT * FROM dbo.Other2")})
	// Missing: no batch for its connection.
	f.add(store.Event{ID: "amiss", OccurredAt: base.Add(20 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.M"), SequenceNo: 4,
		Raw: egRaw("c6", "F1", 200, 1, "", 0, 0, 0, "SELECT * FROM dbo.M"), Statement: strPtr("SELECT * FROM dbo.M")})
	// Linked control group.
	f.add(store.Event{ID: "bl", OccurredAt: base.Add(30 * time.Second), Category: "admin", Action: "BATCH_COMPLETED",
		ObjectName: strPtr("App"), SequenceNo: 6,
		Raw: egRaw("c7", "F1", 300, 1, "gl", 1, 1, 1000, "SELECT * FROM dbo.L"), Statement: strPtr("SELECT * FROM dbo.L")})
	f.add(store.Event{ID: "al", OccurredAt: base.Add(29500 * time.Millisecond), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.L"), SequenceNo: 5,
		Raw: egRaw("c7", "F1", 310, 1, "", 0, 0, 0, "SELECT * FROM dbo.L"), Statement: strPtr("SELECT * FROM dbo.L")})

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped = %d %#v", code, body)
	}
	items := egItems(t, body)
	if egInt(body, "total") != 3 || len(items) != 3 {
		t.Fatalf("grouped total=%d items=%d, want 3 (ambiguous/missing standalone, linked parent, unlinked batches hidden): %#v",
			egInt(body, "total"), len(items), items)
	}
	byID := map[string]map[string]any{}
	for _, item := range items {
		byID[egStr(item, "id")] = item
	}
	if it := byID["aamb"]; it == nil || egStr(it, "group_role") != "standalone" ||
		egStr(it, "group_link") != "ambiguous" || egInt(it, "group_count") != 0 {
		t.Errorf("ambiguous item = %#v", it)
	}
	if it := byID["amiss"]; it == nil || egStr(it, "group_role") != "standalone" ||
		egStr(it, "group_link") != "missing" || egInt(it, "group_count") != 0 {
		t.Errorf("missing item = %#v", it)
	}
	if it := byID["bl"]; it == nil || egStr(it, "group_role") != "parent" ||
		egStr(it, "group_link") != "linked" || !sameStrings(egChildIDs(it), []string{"al"}) {
		t.Errorf("linked item = %#v", it)
	}
	if _, ok := byID["b4"]; ok {
		t.Errorf("hidden ambiguous batch row leaked as item: %#v", body)
	}
	if _, ok := byID["b5"]; ok {
		t.Errorf("hidden ambiguous batch row leaked as item: %#v", body)
	}

	code, detail := egJSON(t, h, "/api/events/aamb")
	if code != http.StatusOK {
		t.Fatalf("detail aamb = %d %#v", code, detail)
	}
	group, _ := detail["group"].(map[string]any)
	if group == nil || egStr(group, "group_role") != "standalone" || egStr(group, "group_link") != "ambiguous" {
		t.Errorf("detail aamb group = %#v", group)
	}
}

func TestEventsGroupedSameSessionAndTimeDifferentConnectionsNotMerged(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	at := base.Add(10 * time.Second)
	addPair := func(prefix, conn, group, stmt, object string, seq uint64) {
		f.add(store.Event{ID: prefix + "b", OccurredAt: at, SessionID: "shared", Category: "admin",
			Action: "BATCH_COMPLETED", ObjectName: strPtr("App"), SequenceNo: seq + 2,
			Raw: egRaw(conn, "F1", 100, 1, group, 2, 2, 1000, stmt), Statement: strPtr(stmt)})
		f.add(store.Event{ID: prefix + "a", OccurredAt: at.Add(-500 * time.Millisecond), SessionID: "shared",
			Category: "dml", Action: "SELECT", ObjectName: strPtr(object), SequenceNo: seq + 1,
			Raw: egRaw(conn, "F1", 110, 2, "", 0, 0, 0, stmt), Statement: strPtr(stmt)})
	}
	addPair("x", "conn-x", "gx", "SELECT * FROM dbo.X", "dbo.X", 1)
	addPair("y", "conn-y", "gy", "SELECT * FROM dbo.Y", "dbo.Y", 10)

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped = %d %#v", code, body)
	}
	items := egItems(t, body)
	if egInt(body, "total") != 2 || len(items) != 2 {
		t.Fatalf("grouped total=%d items=%d, want 2: %#v", egInt(body, "total"), len(items), items)
	}
	byParent := map[string][]string{}
	for _, it := range items {
		byParent[egStr(it, "id")] = egChildIDs(it)
	}
	if !sameStrings(byParent["xb"], []string{"xa"}) || !sameStrings(byParent["yb"], []string{"ya"}) {
		t.Fatalf("same time+session rows merged across connections: %#v", byParent)
	}
}

func TestEventsGroupedPaginationByGroup(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	batchStmt := "SELECT * FROM dbo.A; SELECT * FROM dbo.B"
	f.add(store.Event{ID: "b1", OccurredAt: base.Add(10 * time.Second), Category: "admin", Action: "BATCH_COMPLETED",
		ObjectName: strPtr("App"), SequenceNo: 10,
		Raw: egRaw("c1", "F1", 100, 1, "g1", 2, 2, 20000, batchStmt), Statement: strPtr(batchStmt)})
	f.add(store.Event{ID: "a1a", OccurredAt: base.Add(time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.A"), SequenceNo: 1,
		Raw: egRaw("c1", "F1", 101, 1, "", 0, 0, 0, "SELECT * FROM dbo.A"), Statement: strPtr("SELECT * FROM dbo.A")})
	f.add(store.Event{ID: "a1b", OccurredAt: base.Add(2 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.B"), SequenceNo: 2,
		Raw: egRaw("c1", "F1", 102, 2, "", 0, 0, 0, "SELECT * FROM dbo.B"), Statement: strPtr("SELECT * FROM dbo.B")})
	f.add(store.Event{ID: "l1", OccurredAt: base.Add(20 * time.Second), Category: "login", Action: "LOGIN_SUCCESS",
		SequenceNo: 20, Raw: "{}"})
	f.add(store.Event{ID: "b2", OccurredAt: base.Add(30 * time.Second), Category: "admin", Action: "BATCH_COMPLETED",
		ObjectName: strPtr("App"), SequenceNo: 30,
		Raw: egRaw("c2", "F1", 200, 1, "g2", 1, 1, 5000, "SELECT * FROM dbo.C"), Statement: strPtr("SELECT * FROM dbo.C")})
	f.add(store.Event{ID: "a2", OccurredAt: base.Add(29 * time.Second), Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.C"), SequenceNo: 29,
		Raw: egRaw("c2", "F1", 201, 1, "", 0, 0, 0, "SELECT * FROM dbo.C"), Statement: strPtr("SELECT * FROM dbo.C")})

	cases := []struct {
		target       string
		wantIDs      []string
		wantLimit    int
		wantOffset   int
		wantChildren map[string][]string
	}{
		{"/api/events?grouped=1&limit=1&offset=0", []string{"b2"}, 1, 0, map[string][]string{"b2": {"a2"}}},
		{"/api/events?grouped=1&limit=1&offset=1", []string{"l1"}, 1, 1, nil},
		{"/api/events?grouped=1&limit=1&offset=2", []string{"b1"}, 1, 2, map[string][]string{"b1": {"a1a", "a1b"}}},
		{"/api/events?grouped=1&limit=1&offset=3", []string{}, 1, 3, nil},
		{"/api/events?grouped=1&limit=2&offset=1", []string{"l1", "b1"}, 2, 1, map[string][]string{"b1": {"a1a", "a1b"}}},
	}
	for _, tc := range cases {
		t.Run(tc.target, func(t *testing.T) {
			code, body := egJSON(t, h, tc.target)
			if code != http.StatusOK {
				t.Fatalf("status = %d %#v", code, body)
			}
			items := egItems(t, body)
			got := make([]string, len(items))
			for i, it := range items {
				got[i] = egStr(it, "id")
				if tc.wantChildren != nil {
					if want, ok := tc.wantChildren[got[i]]; ok && !sameStrings(egChildIDs(it), want) {
						t.Errorf("group %s children = %v, want %v (never split across pages)", got[i], egChildIDs(it), want)
					}
				}
			}
			if !sameStrings(got, tc.wantIDs) || egInt(body, "total") != 3 ||
				egInt(body, "limit") != tc.wantLimit || egInt(body, "offset") != tc.wantOffset {
				t.Fatalf("%s = ids %v total %d limit %d offset %d, want %v total 3 limit %d offset %d",
					tc.target, got, egInt(body, "total"), egInt(body, "limit"), egInt(body, "offset"),
					tc.wantIDs, tc.wantLimit, tc.wantOffset)
			}
			if len(tc.wantIDs) == 0 && !strings.Contains(fmt.Sprint(body["items"]), "[]") {
				// decodePage guarantees [] for empty slices; this checks the raw contract too.
				rec := get(t, h, tc.target)
				if !strings.Contains(rec.Body.String(), `"items":[]`) {
					t.Errorf("empty page must encode items as []: %s", rec.Body.String())
				}
			}
		})
	}
}

func TestEventsGroupedChildrenBounded(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	total := store.MaxGroupChildren + 5
	batchStmt := "SELECT * FROM dbo.Big"
	f.add(store.Event{ID: "bigb", OccurredAt: base.Add(200 * time.Second), Category: "admin", Action: "BATCH_COMPLETED",
		ObjectName: strPtr("App"), SequenceNo: 1000,
		Raw: egRaw("c1", "F1", 100, 1, "gbig", int64(total), int64(total), 300000, batchStmt), Statement: strPtr(batchStmt)})
	for i := 1; i <= total; i++ {
		f.add(store.Event{ID: fmt.Sprintf("acc%03d", i), OccurredAt: base.Add(time.Duration(i) * time.Second),
			Category: "dml", Action: "SELECT", ObjectName: strPtr("dbo.Big"), SequenceNo: uint64(i),
			Raw:       egRaw("c1", "F1", int64(100+i), 1, "", 0, 0, 0, "SELECT * FROM dbo.Big"),
			Statement: strPtr("SELECT * FROM dbo.Big")})
	}

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped = %d %#v", code, body)
	}
	items := egItems(t, body)
	if len(items) != 1 || egStr(items[0], "id") != "bigb" {
		t.Fatalf("items = %#v", items)
	}
	it := items[0]
	children := egChildIDs(it)
	if egInt(it, "group_count") != total || egInt(it, "children_total") != total ||
		it["children_truncated"] != true || len(children) != store.MaxGroupChildren {
		t.Fatalf("bounded parent group_count=%d children_total=%d truncated=%v len=%d, want %d/%d/true/%d",
			egInt(it, "group_count"), egInt(it, "children_total"), it["children_truncated"], len(children),
			total, total, store.MaxGroupChildren)
	}
	if children[0] != "acc001" || children[len(children)-1] != fmt.Sprintf("acc%03d", store.MaxGroupChildren) {
		t.Errorf("children not chronological/truncated: first %s last %s", children[0], children[len(children)-1])
	}

	code, detail := egJSON(t, h, "/api/events/bigb")
	if code != http.StatusOK {
		t.Fatalf("detail = %d %#v", code, detail)
	}
	group, _ := detail["group"].(map[string]any)
	if group == nil || egInt(group, "children_total") != total || group["children_truncated"] != true ||
		len(egChildIDs(group)) != store.MaxGroupChildren {
		t.Fatalf("detail group bounds = %#v", group)
	}
}

func TestEventsGroupedLongSplitStatementBounded(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	const parts = store.MaxStatementParts + 6
	for i := 1; i <= parts; i++ {
		text := fmt.Sprintf("[p%02d]", i)
		f.add(store.Event{ID: fmt.Sprintf("p%02d", i), OccurredAt: base, Category: "dml", Action: "SELECT",
			ObjectName: strPtr("dbo.Long"), SequenceNo: uint64(i),
			Raw: egSplitRaw("g-long", i, text), Statement: strPtr(text)})
	}
	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped = %d %#v", code, body)
	}
	items := egItems(t, body)
	if len(items) != 1 || egStr(items[0], "id") != "p01" || items[0]["split_part"] != true {
		t.Fatalf("long split grouped = %#v", items)
	}
	if got := len(egStr(items[0], "statement")); got > store.MaxJoinedStatementBytes || got == 0 {
		t.Fatalf("grouped joined statement length = %d, want bounded non-empty", got)
	}
	code, detail := egJSON(t, h, "/api/events/p01")
	if code != http.StatusOK {
		t.Fatalf("detail = %d %#v", code, detail)
	}
	partList, _ := detail["parts"].([]any)
	if len(partList) > store.MaxStatementParts || len(partList) != store.MaxStatementParts {
		t.Fatalf("detail parts = %d, want bounded %d", len(partList), store.MaxStatementParts)
	}
}
