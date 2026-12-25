package store

import (
	"context"
	"encoding/json"
	"fmt"
	"testing"
	"time"
)

func linkTestRaw(conn, file string, offset, seqNum int64, group string, affected, response, duration int64) string {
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

func newLinkStore(t *testing.T) (*Store, time.Time) {
	t.Helper()
	s := openAlarmStore(t)
	ctx := context.Background()
	base := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	if err := s.CreateInstance(ctx, InstanceRecord{ID: "i1", Name: "one", Engine: "sqlserver", Categories: "dml,admin"}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.SetRowCounts(ctx, "i1", "App", "admin", true, base.Add(-time.Hour)); err != nil {
		t.Fatal(err)
	}
	return s, base
}

func insertLinkTestEvent(t *testing.T, s *Store, id, category, action, object, raw string, at time.Time, seqNo uint64) Event {
	t.Helper()
	db := "App"
	var obj *string
	if object != "" {
		obj = &object
	}
	e := Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", DatabaseName: &db,
		Engine: "sql_server", Category: category, Action: action, Principal: "alice",
		ObjectName: obj, Success: true, Severity: "info", SessionID: "s", SequenceNo: seqNo, Raw: raw,
	}
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
	return e
}

func TestLinkRuleSameTimestampBatchOrderedFirst(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	// Live SQL Server emits the BCM before the access row for the same
	// event_time and audit_file_offset/sequence_number; stored sequence_no
	// follows that order.
	batch := insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 100, 1, "", 3, 3, 10), at, 1)
	access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.T",
		linkTestRaw("c1", "F1", 100, 1, "", 0, 0, 0), at, 2)

	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" {
		t.Fatalf("access query_result = %+v, want linked to b1", qr)
	}
	if qr.BatchID != "b1" || qr.RowsReturned != 3 || qr.RowsAffected != 3 || qr.DurationMs != 10 {
		t.Errorf("access query_result = %+v", qr)
	}
	if got := fmt.Sprint(qr.Tables); got != "[dbo.T]" {
		t.Errorf("tables = %s, want [dbo.T]", got)
	}
	bqr, err := s.QueryResultForEvent(ctx, batch)
	if err != nil {
		t.Fatal(err)
	}
	if bqr == nil || bqr.BatchID != "b1" || fmt.Sprint(bqr.Tables) != "[dbo.T]" {
		t.Errorf("batch query_result = %+v, want tables [dbo.T]", bqr)
	}
	res, err := s.AnnotateEventQueryResults(ctx, []Event{access, batch})
	if err != nil {
		t.Fatal(err)
	}
	if got := res["a1"]; got.Unlinked != "" || got.RowsReturned != 3 || got.RowsAffected != 3 || got.DurationMs != 10 {
		t.Errorf("list annotation = %+v", got)
	}
}

func TestLinkRuleEarliestBatchEndWinsOverLaterWaitfor(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	own := insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 100, 1, "", 3, 3, 10), at, 1)
	access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.T",
		linkTestRaw("c1", "F1", 100, 1, "", 0, 0, 0), at, 2)
	// A later WAITFOR batch on the same connection whose window also covers the
	// access time must not win over the access's own batch at the same end.
	waitfor := insertLinkTestEvent(t, s, "b2", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 200, 1, "", 0, 0, 400), at.Add(400*time.Millisecond), 3)
	_ = waitfor

	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.BatchID != own.ID || qr.RowsReturned != 3 || qr.DurationMs != 10 {
		t.Fatalf("access query_result = %+v, want own batch %s", qr, own.ID)
	}
	// A later access whose only window candidate is the WAITFOR batch gets it.
	later := insertLinkTestEvent(t, s, "a2", "dml", "SELECT", "dbo.W",
		linkTestRaw("c1", "F1", 210, 1, "", 0, 0, 0), at.Add(100*time.Millisecond), 4)
	qr2, err := s.QueryResultForEvent(ctx, later)
	if err != nil {
		t.Fatal(err)
	}
	if qr2 == nil || qr2.Unlinked != "" || qr2.BatchID != "b2" || qr2.RowsReturned != 0 || qr2.DurationMs != 400 {
		t.Errorf("later access = %+v, want waitfor b2", qr2)
	}
}

func TestLinkRuleConcurrentConnections(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	// Batch of c2 stored first must never answer c1's access.
	insertLinkTestEvent(t, s, "b2", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c2", "F1", 100, 1, "", 99, 99, 20), at, 1)
	insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 100, 1, "", 5, 5, 20), at, 2)
	access1 := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.C1",
		linkTestRaw("c1", "F1", 100, 1, "", 0, 0, 0), at, 3)
	access2 := insertLinkTestEvent(t, s, "a2", "dml", "SELECT", "dbo.C2",
		linkTestRaw("c2", "F1", 100, 1, "", 0, 0, 0), at, 4)
	access3 := insertLinkTestEvent(t, s, "a3", "dml", "SELECT", "dbo.C3",
		linkTestRaw("c3", "F1", 100, 1, "", 0, 0, 0), at, 5)

	for _, c := range []struct {
		ev      Event
		batchID string
		rows    int64
		missing bool
	}{
		{access1, "b1", 5, false},
		{access2, "b2", 99, false},
		{access3, "", 0, true},
	} {
		qr, err := s.QueryResultForEvent(ctx, c.ev)
		if err != nil {
			t.Fatal(err)
		}
		if c.missing {
			if qr == nil || qr.Unlinked != "missing" {
				t.Errorf("%s query_result = %+v, want missing", c.ev.ID, qr)
			}
			continue
		}
		if qr == nil || qr.Unlinked != "" || qr.BatchID != c.batchID || qr.RowsReturned != c.rows {
			t.Errorf("%s query_result = %+v, want batch %s rows %d", c.ev.ID, qr, c.batchID, c.rows)
		}
	}
}

func TestLinkRuleSplitBatchAndTables(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	// Split batch rows repeat the counts and are stored before the access
	// events, as SQL Server emits them.
	insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 100, 1, "g1", 20, 20, 50), at, 1)
	insertLinkTestEvent(t, s, "b2", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 100, 2, "g1", 20, 20, 50), at, 2)
	a1 := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.A",
		linkTestRaw("c1", "F1", 100, 1, "", 0, 0, 0), at, 3)
	a2 := insertLinkTestEvent(t, s, "a2", "dml", "SELECT", "dbo.B",
		linkTestRaw("c1", "F1", 100, 1, "", 0, 0, 0), at, 4)
	// RPC inner SELECT arrives as a separate RPC_COMPLETED row with a plain
	// SELECT access event.
	insertLinkTestEvent(t, s, "r1", "dml", "RPC_COMPLETED", "App",
		linkTestRaw("c2", "F1", 200, 1, "", 7, 7, 30), at, 5)
	rpcAccess := insertLinkTestEvent(t, s, "ra1", "dml", "SELECT", "dbo.P",
		linkTestRaw("c2", "F1", 200, 1, "", 0, 0, 0), at, 6)

	qr, err := s.QueryResultForEvent(ctx, a1)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.RowsReturned != 20 || qr.RowsAffected != 20 || qr.DurationMs != 50 {
		t.Fatalf("split batch query_result = %+v, want 20 once", qr)
	}
	if got := fmt.Sprint(qr.Tables); got != "[dbo.A dbo.B]" {
		t.Errorf("tables = %s, want [dbo.A dbo.B]", got)
	}
	qr2, err := s.QueryResultForEvent(ctx, a2)
	if err != nil {
		t.Fatal(err)
	}
	if qr2 == nil || qr2.BatchID != qr.BatchID || qr2.RowsReturned != 20 {
		t.Errorf("second access = %+v, want same split batch", qr2)
	}
	rqr, err := s.QueryResultForEvent(ctx, rpcAccess)
	if err != nil {
		t.Fatal(err)
	}
	if rqr == nil || rqr.Unlinked != "" || rqr.BatchID != "r1" || rqr.RowsReturned != 7 || rqr.DurationMs != 30 {
		t.Errorf("rpc access = %+v", rqr)
	}
}

func TestLinkRuleTieOnEarliestEndIsAmbiguous(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 100, 1, "", 10, 10, 100), at, 1)
	insertLinkTestEvent(t, s, "b2", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 200, 1, "", 20, 20, 200), at, 2)
	access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.T",
		linkTestRaw("c1", "F1", 100, 1, "", 0, 0, 0), at, 3)
	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "ambiguous" {
		t.Errorf("tie query_result = %+v, want ambiguous", qr)
	}
}
