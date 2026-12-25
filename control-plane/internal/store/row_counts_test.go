package store_test

import (
	"context"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestListRowCountsScriptAppliedUsesReceiptTimeOnly(t *testing.T) {
	st, _ := openTemp(t)
	ctx := context.Background()
	db := "App"
	enabled := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i1", Name: "one", Engine: "sqlserver", Categories: "dml"}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := st.SetRowCounts(ctx, "i1", db, "admin", true, enabled); err != nil {
		t.Fatal(err)
	}
	// A pre-existing batch from a server with a fast clock occurred after
	// enabling but was received before it: it must not mark the script applied.
	skewed := store.Event{
		ID: "b-skewed", OccurredAt: enabled.Add(time.Hour), ReceivedAt: enabled.Add(-time.Minute),
		InstanceID: "i1", DatabaseName: &db, Engine: "sql_server", Category: "admin",
		Action: "BATCH_COMPLETED", Principal: "alice", Success: true, Severity: "info",
		SessionID: "s", SequenceNo: 1, Raw: `{"affected_rows":1,"response_rows":1,"duration_milliseconds":1}`,
	}
	if err := st.Insert(ctx, skewed); err != nil {
		t.Fatal(err)
	}
	items, err := st.ListRowCounts(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(items) != 1 || items[0].ScriptApplied || items[0].LastBatchAt != nil {
		t.Fatalf("before receipt: items = %+v, want script_applied false and last_batch_at null", items)
	}

	// Once a batch is received at or after enabled_at it marks the script
	// applied; last_batch_at is the newest occurred_at among those received.
	received := store.Event{
		ID: "b-received", OccurredAt: enabled.Add(2 * time.Hour), ReceivedAt: enabled.Add(time.Second),
		InstanceID: "i1", DatabaseName: &db, Engine: "sql_server", Category: "admin",
		Action: "BATCH_COMPLETED", Principal: "alice", Success: true, Severity: "info",
		SessionID: "s", SequenceNo: 2, Raw: `{"affected_rows":2,"response_rows":2,"duration_milliseconds":2}`,
	}
	if err := st.Insert(ctx, received); err != nil {
		t.Fatal(err)
	}
	items, err = st.ListRowCounts(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(items) != 1 || !items[0].ScriptApplied || items[0].LastBatchAt == nil ||
		!items[0].LastBatchAt.Equal(enabled.Add(2*time.Hour)) {
		t.Fatalf("after receipt: items = %+v, want script_applied true and last_batch_at newest occurred", items)
	}
}
