package main

import (
	"bytes"
	"context"
	"log/slog"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func mustTime(t *testing.T, value string) time.Time {
	t.Helper()
	parsed, err := time.Parse("2006-01-02T15:04:05.000000000Z", value)
	if err != nil {
		t.Fatal(err)
	}
	return parsed
}

func retentionEvent(id string, seq uint64, at time.Time) store.Event {
	return store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver",
		Category: "dml", Action: "SELECT", Principal: "sa", Success: true, Severity: "info",
		SessionID: "s", SequenceNo: seq, Raw: "{}",
	}
}

func TestRunRetentionOnceDeletesOldAndLogsSummary(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	now := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	if err := st.SetRetentionDays(ctx, 30); err != nil {
		t.Fatal(err)
	}
	if _, _, _, err := st.InsertBatch(ctx, []store.Event{
		retentionEvent("old", 1, now.AddDate(0, 0, -31)),
		retentionEvent("boundary", 2, now.AddDate(0, 0, -30)),
		retentionEvent("new", 3, now.AddDate(0, 0, -1)),
	}); err != nil {
		t.Fatal(err)
	}
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, nil))
	if err := runRetentionOnce(ctx, st, func() time.Time { return now }, log); err != nil {
		t.Fatalf("runRetentionOnce: %v", err)
	}
	evs, total, err := st.QueryEvents(ctx, store.EventFilter{Limit: store.MaxEventLimit})
	if err != nil || total != 2 {
		t.Fatalf("remaining events = %d (%v), err %v; want 2", total, evs, err)
	}
	for _, e := range evs {
		if e.ID == "old" {
			t.Fatal("old event was not deleted")
		}
	}
	if !strings.Contains(logs.String(), "retention: deleted 1 events older than 2026-02-08T12:00:00Z") {
		t.Fatalf("log missing retention summary: %s", logs.String())
	}

	logs.Reset()
	if err := runRetentionOnce(ctx, st, func() time.Time { return now }, log); err != nil {
		t.Fatal(err)
	}
	if strings.Contains(logs.String(), "retention: deleted") {
		t.Fatalf("second run logged summary with no deletion: %s", logs.String())
	}

	if err := st.SetRetentionDays(ctx, 0); err != nil {
		t.Fatal(err)
	}
	if _, _, _, err := st.InsertBatch(ctx, []store.Event{
		retentionEvent("old2", 4, now.AddDate(0, 0, -100)),
	}); err != nil {
		t.Fatal(err)
	}
	logs.Reset()
	if err := runRetentionOnce(ctx, st, func() time.Time { return now }, log); err != nil {
		t.Fatal(err)
	}
	if _, total, err := st.QueryEvents(ctx, store.EventFilter{Limit: store.MaxEventLimit}); err != nil || total != 3 {
		t.Fatalf("retention 0 deleted events: total = %d, err %v", total, err)
	}
	if strings.Contains(logs.String(), "retention: deleted") {
		t.Fatalf("retention 0 logged deletion: %s", logs.String())
	}
}
