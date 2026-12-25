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
		linkTestRawStmt("c1", "F1", 200, 1, "", 0, 0, 400, "WAITFOR DELAY '00:00:00.400'"), at.Add(400*time.Millisecond), 3)
	_ = waitfor

	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.BatchID != own.ID || qr.RowsReturned != 3 || qr.DurationMs != 10 {
		t.Fatalf("access query_result = %+v, want own batch %s", qr, own.ID)
	}
	// A later access whose only window candidate is the control-only WAITFOR
	// batch stays missing (session-control batches never link).
	later := insertLinkTestEvent(t, s, "a2", "dml", "SELECT", "dbo.W",
		linkTestRaw("c1", "F1", 210, 1, "", 0, 0, 0), at.Add(100*time.Millisecond), 4)
	qr2, err := s.QueryResultForEvent(ctx, later)
	if err != nil {
		t.Fatal(err)
	}
	if qr2 == nil || qr2.Unlinked != "missing" {
		t.Errorf("later access = %+v, want missing (WAITFOR excluded)", qr2)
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

func linkTestRawStmt(conn, file string, offset, seqNum int64, group string, affected, response, duration int64, statement string) string {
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

func TestLinkRuleSelectTiedWithSetTextsize(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	insertLinkTestEvent(t, s, "b-set", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SET TEXTSIZE 4096"), at, 1)
	insertLinkTestEvent(t, s, "b-sel", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 3, 3, 10, "SELECT * FROM dbo.T"), at, 2)
	access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.T",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.T"), at, 3)
	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.BatchID != "b-sel" || qr.RowsReturned != 3 || qr.DurationMs != 10 {
		t.Fatalf("query_result = %+v, want SELECT batch b-sel", qr)
	}
	if got := fmt.Sprint(qr.Tables); got != "[dbo.T]" {
		t.Errorf("tables = %s, want [dbo.T]", got)
	}
}

func TestLinkRuleExecInnerSelectsTiedWithBootstrap(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	insertLinkTestEvent(t, s, "b-boot", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SET QUOTED_IDENTIFIER OFF; SET ANSI_NULLS ON"), at, 1)
	insertLinkTestEvent(t, s, "b-exec", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 7, 7, 20, "SET QUOTED_IDENTIFIER OFF; EXEC [dbo].[Proc]"), at, 2)
	a1 := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.Inner1",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.Inner1"), at, 3)
	a2 := insertLinkTestEvent(t, s, "a2", "dml", "SELECT", "dbo.Inner2",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.Inner2"), at, 4)
	for _, a := range []Event{a1, a2} {
		qr, err := s.QueryResultForEvent(ctx, a)
		if err != nil {
			t.Fatal(err)
		}
		if qr == nil || qr.Unlinked != "" || qr.BatchID != "b-exec" || qr.RowsReturned != 7 || qr.DurationMs != 20 {
			t.Errorf("%s query_result = %+v, want EXEC batch b-exec", a.ID, qr)
		}
	}
}

func TestLinkRuleTwoTableBatchTiedWithWaitfor(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	insertLinkTestEvent(t, s, "b-wait", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 1000, "WAITFOR DELAY '00:00:01'"), at, 1)
	insertLinkTestEvent(t, s, "b-two", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 5, 5, 50, "SELECT * FROM dbo.A; SELECT * FROM dbo.B"), at, 2)
	a1 := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.A",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.A"), at, 3)
	a2 := insertLinkTestEvent(t, s, "a2", "dml", "SELECT", "dbo.B",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.B"), at, 4)
	qr, err := s.QueryResultForEvent(ctx, a1)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.BatchID != "b-two" || qr.RowsReturned != 5 || qr.DurationMs != 50 {
		t.Fatalf("a1 query_result = %+v, want two-table batch b-two", qr)
	}
	if got := fmt.Sprint(qr.Tables); got != "[dbo.A dbo.B]" {
		t.Errorf("tables = %s, want [dbo.A dbo.B]", got)
	}
	qr2, err := s.QueryResultForEvent(ctx, a2)
	if err != nil {
		t.Fatal(err)
	}
	if qr2 == nil || qr2.Unlinked != "" || qr2.BatchID != "b-two" {
		t.Errorf("a2 query_result = %+v, want b-two", qr2)
	}
}

func TestLinkRuleStatementCorrespondenceBreaksTie(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 10, 10, 10, "SELECT * FROM dbo.A"), at, 1)
	insertLinkTestEvent(t, s, "b2", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 20, 20, 20, "SELECT * FROM dbo.B"), at, 2)
	access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.A",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "  select   *   from   dbo.A  "), at, 3)
	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.BatchID != "b1" || qr.RowsReturned != 10 {
		t.Fatalf("query_result = %+v, want matching batch b1", qr)
	}
}

func TestLinkRuleStatementTieAmbiguous(t *testing.T) {
	for _, c := range []struct {
		name      string
		b1, b2    string
		statement string
	}{
		{"none matches", "SELECT * FROM dbo.A", "SELECT * FROM dbo.B", "SELECT * FROM dbo.C"},
		{"multiple match", "SELECT * FROM dbo.A", "SELECT * FROM dbo.A JOIN dbo.B", "SELECT * FROM dbo.A"},
	} {
		t.Run(c.name, func(t *testing.T) {
			s, base := newLinkStore(t)
			ctx := context.Background()
			at := base
			insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
				linkTestRawStmt("c1", "F1", 100, 1, "", 10, 10, 10, c.b1), at, 1)
			insertLinkTestEvent(t, s, "b2", "admin", "BATCH_COMPLETED", "App",
				linkTestRawStmt("c1", "F1", 100, 1, "", 20, 20, 20, c.b2), at, 2)
			access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.A",
				linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, c.statement), at, 3)
			qr, err := s.QueryResultForEvent(ctx, access)
			if err != nil {
				t.Fatal(err)
			}
			if qr == nil || qr.Unlinked != "ambiguous" {
				t.Errorf("query_result = %+v, want ambiguous", qr)
			}
		})
	}
}

func TestLinkRuleControlOnlyBatchNeverLinks(t *testing.T) {
	for _, statement := range []string{
		"SET TEXTSIZE 4096; -- comment\nSET QUOTED_IDENTIFIER OFF",
		"/* block ; */ SET @x = ';'; SET NOCOUNT ON; SET QUOTED_IDENTIFIER OFF",
	} {
		t.Run(statement, func(t *testing.T) {
			s, base := newLinkStore(t)
			ctx := context.Background()
			at := base
			insertLinkTestEvent(t, s, "b-ctl", "admin", "BATCH_COMPLETED", "App",
				linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 1000, statement), at, 1)
			access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.T",
				linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.T"), at.Add(-500*time.Millisecond), 2)
			qr, err := s.QueryResultForEvent(ctx, access)
			if err != nil {
				t.Fatal(err)
			}
			if qr == nil || qr.Unlinked != "missing" {
				t.Errorf("query_result = %+v, want missing (control-only batch ignored)", qr)
			}
		})
	}
}

func TestLinkRuleWaitforThenSelectIsReal(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	insertLinkTestEvent(t, s, "b-ctl", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SET TEXTSIZE 4096"), at, 1)
	insertLinkTestEvent(t, s, "b-real", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 4, 4, 100, "WAITFOR DELAY '00:00:00.100'; SELECT * FROM dbo.A"), at, 2)
	access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.A",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.A"), at, 3)
	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.BatchID != "b-real" || qr.RowsReturned != 4 || qr.DurationMs != 100 {
		t.Fatalf("query_result = %+v, want real WAITFOR+SELECT batch", qr)
	}
}

func TestLinkRuleMultilineSetThenSelectIsReal(t *testing.T) {
	for _, statement := range []string{
		"SET NOCOUNT ON\nSELECT * FROM dbo.T",
		"SET TEXTSIZE 4096\r\nSELECT * FROM dbo.T",
		"WAITFOR DELAY '00:00:01'\nSELECT * FROM dbo.T",
		"USE [App]\nSELECT * FROM dbo.T",
		"SET TEXTSIZE 4096 -- comment\nSELECT * FROM dbo.T",
	} {
		t.Run(statement, func(t *testing.T) {
			s, base := newLinkStore(t)
			ctx := context.Background()
			at := base
			insertLinkTestEvent(t, s, "b-ctl", "admin", "BATCH_COMPLETED", "App",
				linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SET TEXTSIZE 4096"), at, 1)
			insertLinkTestEvent(t, s, "b-real", "admin", "BATCH_COMPLETED", "App",
				linkTestRawStmt("c1", "F1", 100, 1, "", 3, 3, 10, statement), at, 2)
			access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "dbo.T",
				linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM dbo.T"), at, 3)
			qr, err := s.QueryResultForEvent(ctx, access)
			if err != nil {
				t.Fatal(err)
			}
			if qr == nil || qr.Unlinked != "" || qr.BatchID != "b-real" || qr.RowsReturned != 3 || qr.DurationMs != 10 {
				t.Fatalf("query_result = %+v, want multiline real batch b-real", qr)
			}
		})
	}
}

func TestLinkRuleBracketIdentifierWithCommentMarker(t *testing.T) {
	s, base := newLinkStore(t)
	ctx := context.Background()
	at := base
	stmt := "SET IDENTITY_INSERT [Orders--2026] ON; SELECT * FROM [Orders--2026]"
	insertLinkTestEvent(t, s, "b-real", "admin", "BATCH_COMPLETED", "App",
		linkTestRawStmt("c1", "F1", 100, 1, "", 6, 6, 20, stmt), at, 1)
	access := insertLinkTestEvent(t, s, "a1", "dml", "SELECT", "[Orders--2026]",
		linkTestRawStmt("c1", "F1", 100, 1, "", 0, 0, 0, "SELECT * FROM [Orders--2026]"), at, 2)
	qr, err := s.QueryResultForEvent(ctx, access)
	if err != nil {
		t.Fatal(err)
	}
	if qr == nil || qr.Unlinked != "" || qr.BatchID != "b-real" || qr.RowsReturned != 6 || qr.DurationMs != 20 {
		t.Fatalf("query_result = %+v, want bracket-identifier batch linked", qr)
	}
}

func TestLinkRuleControlStatementParsing(t *testing.T) {
	for _, c := range []struct {
		statement string
		want      bool
	}{
		{"", false},
		{"SET TEXTSIZE 4096", true},
		{"SET TEXTSIZE 4096; USE [App]", false},
		{"SET TEXTSIZE 4096; SET QUOTED_IDENTIFIER OFF", true},
		{"waitfor delay '00:00:01'", true},
		{"-- comment\n/* block ; */ SET @x = ';'; SET QUOTED_IDENTIFIER OFF", true},
		{"SET @x = ';'", true},
		{"SETTINGS x", false},
		{"SET @x = 'WAITFOR'; SELECT 1", false},
		{"WAITFOR DELAY '00:00:01'; SELECT 1", false},
		{"SELECT ';'; USE [App]", false},
		{"EXEC dbo.P", false},
		{"SET NOCOUNT ON\nSELECT * FROM dbo.T", false},
		{"SET TEXTSIZE 4096\r\nSELECT * FROM dbo.T", false},
		{"WAITFOR DELAY '00:00:01'\nSELECT * FROM dbo.T", false},
		{"USE [App]\nSELECT * FROM dbo.T", false},
		{"SET TEXTSIZE 4096 -- comment\nSELECT * FROM dbo.T", false},
		{"SET NOCOUNT ON EXEC dbo.P", false},
		{"SET NOCOUNT ON; SET QUOTED_IDENTIFIER OFF", true},
		{"SET TEXTSIZE 4096\r\nSET QUOTED_IDENTIFIER OFF", true},
		{"/* SELECT */ SET NOCOUNT ON", true},
		{"SET X 'SELECT'", true},
		{"-- ñandú SELECT\nSET NOCOUNT ON", true},
		{"SET NOCOUNT ON\nSELECT N'ñandú'", false},
		{"SET IDENTITY_INSERT [Orders--2026] ON; SELECT * FROM [Orders--2026]", false},
		{"SET IDENTITY_INSERT [Orders/*2026] ON; SELECT * FROM [Orders/*2026]", false},
		{"USE [SELECT]", true},
		{"SET IDENTITY_INSERT [Orders--2026] ON", true},
		{"SET IDENTITY_INSERT [a]]b--c] ON", true},
		{"SET IDENTITY_INSERT [a]]b--c] ON; SELECT 1", false},
		{"USE [abc", true},
		{"SELECT [abc", false},
	} {
		if got := isControlOnlyBatchStatement(c.statement); got != c.want {
			t.Errorf("isControlOnlyBatchStatement(%q) = %v, want %v", c.statement, got, c.want)
		}
	}
}
