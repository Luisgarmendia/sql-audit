package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestEventsGroupedScanCappedSmallDBAndFlatContract(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	for i := 1; i <= 3; i++ {
		f.add(store.Event{ID: fmt.Sprintf("e%d", i), OccurredAt: base.Add(time.Duration(i) * time.Second),
			Category: "login", Action: "LOGIN_SUCCESS", SequenceNo: uint64(i), Raw: "{}"})
	}

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped status = %d %#v", code, body)
	}
	if got, ok := body["scan_capped"]; !ok || got != false {
		t.Fatalf("small grouped scan_capped = %#v (present %v), want false", got, ok)
	}
	if egInt(body, "total") != 3 || len(egItems(t, body)) != 3 {
		t.Fatalf("small grouped total = %d items = %d, want 3/3", egInt(body, "total"), len(egItems(t, body)))
	}

	rec := get(t, h, "/api/events")
	if rec.Code != http.StatusOK {
		t.Fatalf("flat status = %d %s", rec.Code, rec.Body)
	}
	var flat map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &flat); err != nil {
		t.Fatalf("decode flat: %v", err)
	}
	if _, ok := flat["scan_capped"]; ok {
		t.Fatalf("flat response carries scan_capped: %s", rec.Body)
	}
}

func TestEventsGroupedBoundedScanCapsAndPaginates(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 0, 0, 0, 0, time.UTC)
	const total = 5100
	events := make([]store.Event, total)
	for i := range total {
		events[i] = store.Event{
			ID: fmt.Sprintf("e%05d", i+1), OccurredAt: base.Add(time.Duration(i) * time.Second),
			ReceivedAt: base.Add(time.Duration(i) * time.Second), InstanceID: "i1", DatabaseName: strPtr("App"),
			Engine: "sql_server", Category: "login", Action: "LOGIN_SUCCESS", Principal: "alice",
			Success: true, Severity: "info", SessionID: "s1", SequenceNo: uint64(i + 1), Raw: "{}",
		}
	}
	if _, _, _, err := f.st.InsertBatch(context.Background(), events); err != nil {
		t.Fatalf("insert events: %v", err)
	}

	// limit=50 offset=0 -> scan cap 5000 events, smaller than the 5100 matches.
	code, body := egJSON(t, h, "/api/events?grouped=1&limit=50&offset=0")
	if code != http.StatusOK {
		t.Fatalf("page 0 status = %d %#v", code, body)
	}
	if body["scan_capped"] != true {
		t.Fatalf("page 0 scan_capped = %#v, want true", body["scan_capped"])
	}
	items := egItems(t, body)
	if len(items) != 50 || egInt(body, "total") != 50 {
		t.Fatalf("page 0 total = %d len = %d, want 50/50", egInt(body, "total"), len(items))
	}
	if egStr(items[0], "id") != "e05100" || egStr(items[49], "id") != "e05051" {
		t.Fatalf("page 0 ids = %s..%s, want e05100..e05051", egStr(items[0], "id"), egStr(items[49], "id"))
	}

	// Same scan window, next page: no duplicate or missing group inside it.
	code, body = egJSON(t, h, "/api/events?grouped=1&limit=50&offset=50")
	if code != http.StatusOK {
		t.Fatalf("page 1 status = %d %#v", code, body)
	}
	if body["scan_capped"] != true {
		t.Fatalf("page 1 scan_capped = %#v, want true", body["scan_capped"])
	}
	items1 := egItems(t, body)
	if len(items1) != 50 || egInt(body, "total") != 100 {
		t.Fatalf("page 1 total = %d len = %d, want 100/50", egInt(body, "total"), len(items1))
	}
	if egStr(items1[0], "id") != "e05050" || egStr(items1[49], "id") != "e05001" {
		t.Fatalf("page 1 ids = %s..%s, want e05050..e05001", egStr(items1[0], "id"), egStr(items1[49], "id"))
	}

	// offset+limit >= 5000 raises the cap to 20000, so all 5100 rows are scanned
	// and total is exact again.
	code, body = egJSON(t, h, "/api/events?grouped=1&limit=50&offset=4950")
	if code != http.StatusOK {
		t.Fatalf("deep page status = %d %#v", code, body)
	}
	if body["scan_capped"] != false {
		t.Fatalf("deep page scan_capped = %#v, want false", body["scan_capped"])
	}
	itemsDeep := egItems(t, body)
	if len(itemsDeep) != 50 || egInt(body, "total") != total {
		t.Fatalf("deep page total = %d len = %d, want %d/50", egInt(body, "total"), len(itemsDeep), total)
	}
	if egStr(itemsDeep[0], "id") != "e00150" || egStr(itemsDeep[49], "id") != "e00101" {
		t.Fatalf("deep page ids = %s..%s, want e00150..e00101", egStr(itemsDeep[0], "id"), egStr(itemsDeep[49], "id"))
	}
}

func TestEventsGroupedBatchParentNearWindowLookback(t *testing.T) {
	h, f := newEGFix(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)

	// An ancient visible event plus thousands of hidden batches after it: the
	// old oldest-first batch load filled its limit with those ancient batches
	// and missed the recent batch that links the recent access event.
	f.add(store.Event{ID: "old-login", OccurredAt: base, Category: "login", Action: "LOGIN_SUCCESS",
		SequenceNo: 1, Raw: "{}"})
	oldBatches := make([]store.Event, 0, 2100)
	for i := range 2100 {
		at := base.Add(time.Duration(i+1) * time.Second)
		oldBatches = append(oldBatches, store.Event{
			ID: fmt.Sprintf("ob%04d", i+1), OccurredAt: at, ReceivedAt: at, InstanceID: "i1",
			DatabaseName: strPtr("App"), Engine: "sql_server", Category: "admin", Action: "BATCH_COMPLETED",
			Principal: "alice", ObjectName: strPtr("App"), Success: true, Severity: "info", SessionID: "s1",
			SequenceNo: uint64(1000 + i), Raw: egRaw("c-old", "F1", int64(5000+i), 1, fmt.Sprintf("og%d", i), 1, 1, 1000,
				"SELECT * FROM dbo.Old"),
			Statement: strPtr("SELECT * FROM dbo.Old"),
		})
	}
	if _, _, _, err := f.st.InsertBatch(context.Background(), oldBatches); err != nil {
		t.Fatalf("insert old batches: %v", err)
	}
	accessAt := base.Add(3000 * time.Second)
	f.add(store.Event{ID: "anew", OccurredAt: accessAt, Category: "dml", Action: "SELECT",
		ObjectName: strPtr("dbo.New"), SequenceNo: 4000,
		Raw:       egRaw("c-new", "F1", 9000, 1, "", 0, 0, 0, "SELECT * FROM dbo.New"),
		Statement: strPtr("SELECT * FROM dbo.New")})
	f.add(store.Event{ID: "bnew", OccurredAt: accessAt.Add(5 * time.Second), Category: "admin",
		Action: "BATCH_COMPLETED", ObjectName: strPtr("App"), SequenceNo: 4001,
		Raw:       egRaw("c-new", "F1", 9010, 1, "gnew", 3, 3, 10000, "SELECT * FROM dbo.New"),
		Statement: strPtr("SELECT * FROM dbo.New")})

	code, body := egJSON(t, h, "/api/events?grouped=1")
	if code != http.StatusOK {
		t.Fatalf("grouped status = %d %#v", code, body)
	}
	byID := map[string]map[string]any{}
	for _, it := range egItems(t, body) {
		byID[egStr(it, "id")] = it
	}
	parent := byID["bnew"]
	if parent == nil || egStr(parent, "group_role") != "parent" ||
		egStr(parent, "group_link") != "linked" || !sameStrings(egChildIDs(parent), []string{"anew"}) {
		t.Fatalf("recent batch parent = %#v, want linked parent of anew", parent)
	}
	if byID["old-login"] == nil || egStr(byID["old-login"], "group_role") != "standalone" {
		t.Fatalf("ancient login = %#v, want standalone", byID["old-login"])
	}
}
