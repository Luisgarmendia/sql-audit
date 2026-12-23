package store

import (
	"context"
	"strings"
	"testing"
	"time"
)

func dayEvent(id string, seq uint64, at time.Time) Event {
	obj := "dbo.t"
	return Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver",
		Category: "dml", Action: "SELECT", Principal: "archuser", ObjectName: &obj,
		Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
	}
}

func TestSetRetentionDaysRejectsAboveMax(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	if err := s.SetRetentionDays(ctx, MaxRetentionDays); err != nil {
		t.Fatalf("set %d: %v", MaxRetentionDays, err)
	}
	if err := s.SetRetentionDays(ctx, MaxRetentionDays+1); err == nil {
		t.Fatal("set 3651 = nil, want error")
	}
	if got, err := s.RetentionDays(ctx); err != nil || got != MaxRetentionDays {
		t.Fatalf("retention after rejected set = %d, %v; want %d", got, err, MaxRetentionDays)
	}
}

func TestArchiveSettingsRoundTrip(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	got, err := s.LoadArchiveSettings(ctx)
	if err != nil || got.Enabled || got.Destination != "" {
		t.Fatalf("default = %+v, %v; want disabled, empty", got, err)
	}
	want := ArchiveSettings{Enabled: true, Destination: `\\srv\share\audit`}
	if err := s.SaveArchiveSettings(ctx, want); err != nil {
		t.Fatal(err)
	}
	if got, err := s.LoadArchiveSettings(ctx); err != nil || got != want {
		t.Fatalf("loaded = %+v, %v; want %+v", got, err, want)
	}
}

func TestArchivedDayUpsertAndList(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	if _, ok, err := s.GetArchivedDay(ctx, "2026-01-01"); err != nil || ok {
		t.Fatalf("missing day = %v, %v", ok, err)
	}
	failed := ArchivedDay{Day: "2026-01-01", Status: ArchiveStatusFailed, Reason: strings.Repeat("x", 5000)}
	if err := s.PutArchivedDay(ctx, failed); err != nil {
		t.Fatal(err)
	}
	got, ok, err := s.GetArchivedDay(ctx, "2026-01-01")
	if err != nil || !ok || got.Status != ArchiveStatusFailed || len(got.Reason) > MaxArchiveReasonLen || got.Reason == "" {
		t.Fatalf("failed day = %+v, %v, %v", got, ok, err)
	}
	at := time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC)
	ok1 := ArchivedDay{Day: "2026-01-01", Rows: 3, Bytes: 100, SHA256: "ab", Path: "p", MaxRowID: 9, VerifiedAt: at, Status: ArchiveStatusVerified}
	if err := s.PutArchivedDay(ctx, ok1); err != nil {
		t.Fatal(err)
	}
	got, _, err = s.GetArchivedDay(ctx, "2026-01-01")
	if err != nil || got != ok1 {
		t.Fatalf("upserted = %+v, %v; want %+v", got, err, ok1)
	}
	pending, err := s.ListArchivedDays(ctx, ArchiveStatusVerified)
	if err != nil || len(pending) != 1 || pending[0].Day != "2026-01-01" {
		t.Fatalf("pending = %+v, %v", pending, err)
	}
	if none, err := s.ListArchivedDays(ctx, ArchiveStatusFailed); err != nil || len(none) != 0 {
		t.Fatalf("failed list = %+v, %v", none, err)
	}
}

func TestStreamCountAndDeleteEventsInDay(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	d1 := time.Date(2026, 3, 1, 23, 59, 59, 999999999, time.UTC)
	d2a := time.Date(2026, 3, 2, 0, 0, 0, 0, time.UTC)
	d2b := time.Date(2026, 3, 2, 12, 0, 0, 0, time.UTC)
	d3 := time.Date(2026, 3, 3, 0, 0, 0, 0, time.UTC)
	if _, _, _, err := s.InsertBatch(ctx, []Event{
		dayEvent("a", 1, d1), dayEvent("c", 3, d2b), dayEvent("b", 2, d2a), dayEvent("d", 4, d3),
	}); err != nil {
		t.Fatal(err)
	}
	max, err := s.MaxEventRowID(ctx)
	if err != nil || max != 4 {
		t.Fatalf("max rowid = %d, %v", max, err)
	}
	// A late event for the same day arrives after the snapshot.
	if _, _, _, err := s.InsertBatch(ctx, []Event{dayEvent("late", 5, d2b.Add(time.Minute))}); err != nil {
		t.Fatal(err)
	}
	var ids []string
	if err := s.StreamEventsInDay(ctx, "2026-03-02", max, func(e Event) error { ids = append(ids, e.ID); return nil }); err != nil {
		t.Fatal(err)
	}
	if strings.Join(ids, ",") != "b,c" {
		t.Fatalf("streamed = %v, want b,c in time order and no late row", ids)
	}
	if n, err := s.CountEventsInDay(ctx, "2026-03-02", max); err != nil || n != 2 {
		t.Fatalf("count = %d, %v", n, err)
	}
	day, ok, err := s.NextEventDayBefore(ctx, time.Date(2026, 3, 3, 0, 0, 0, 0, time.UTC))
	if err != nil || !ok || day != "2026-03-01" {
		t.Fatalf("next day = %q %v %v", day, ok, err)
	}
	if err := s.PutArchivedDay(ctx, ArchivedDay{Day: "2026-03-01", Status: ArchiveStatusArchived}); err != nil {
		t.Fatal(err)
	}
	if day, ok, _ := s.NextEventDayBefore(ctx, time.Date(2026, 3, 3, 0, 0, 0, 0, time.UTC)); !ok || day != "2026-03-02" {
		t.Fatalf("next day after archiving 03-01 = %q %v", day, ok)
	}
	if _, ok, _ := s.NextEventDayBefore(ctx, time.Date(2026, 3, 2, 0, 0, 0, 0, time.UTC)); ok {
		t.Fatal("archived day must not be returned again")
	}

	// Only exported ids of that day go; an id of another day and an unknown id are ignored.
	deleted, err := s.DeleteEventsByID(ctx, "2026-03-02", []string{"b", "c", "a", "nope"})
	if err != nil || deleted != 2 {
		t.Fatalf("deleted = %d, %v; want 2 (b and c only; a is another day)", deleted, err)
	}
	_, total, err := s.QueryEvents(ctx, EventFilter{Limit: MaxEventLimit})
	if err != nil || total != 3 {
		t.Fatalf("remaining = %d, %v; want a, d, late", total, err)
	}
	if n := ftsRowCount(t, s, "archuser"); n != 3 {
		t.Fatalf("fts rows = %d, want 3", n)
	}
	if _, err := s.db.Exec(`INSERT INTO audit_events_fts(audit_events_fts, rank) VALUES('integrity-check', 1)`); err != nil {
		t.Fatalf("fts integrity-check after delete: %v", err)
	}
}

func TestLateRowsSegmentsAndPendingCount(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	at := time.Date(2026, 3, 2, 8, 0, 0, 0, time.UTC)
	if _, _, _, err := s.InsertBatch(ctx, []Event{dayEvent("x", 1, at)}); err != nil {
		t.Fatal(err)
	}
	if n, _ := s.PendingLateRows(ctx); n != 0 {
		t.Fatalf("rows of an unarchived day counted as late: %d", n)
	}
	if err := s.PutArchivedDay(ctx, ArchivedDay{Day: "2026-03-02", Status: ArchiveStatusArchived}); err != nil {
		t.Fatal(err)
	}
	if n, err := s.PendingLateRows(ctx); err != nil || n != 1 {
		t.Fatalf("pending = %d, %v; want 1", n, err)
	}
	if day, ok, err := s.NextLateDay(ctx); err != nil || !ok || day != "2026-03-02" {
		t.Fatalf("late day = %q %v %v", day, ok, err)
	}
	if seq, err := s.NextSegmentSeq(ctx, "2026-03-02"); err != nil || seq != 1 {
		t.Fatalf("first seq = %d, %v", seq, err)
	}
	if err := s.PutArchivedSegment(ctx, ArchivedSegment{ArchivedDay: ArchivedDay{Day: "2026-03-02", Status: ArchiveStatusFailed, Reason: "x"}, Seq: 1}); err != nil {
		t.Fatal(err)
	}
	if seq, _ := s.NextSegmentSeq(ctx, "2026-03-02"); seq != 1 {
		t.Fatalf("seq after an empty failed segment = %d, want 1 again", seq)
	}
	good := ArchivedSegment{ArchivedDay: ArchivedDay{Day: "2026-03-02", Rows: 1, SHA256: "ab", Status: ArchiveStatusVerified, VerifiedAt: at}, Seq: 1}
	if err := s.PutArchivedSegment(ctx, good); err != nil {
		t.Fatal(err)
	}
	if seq, _ := s.NextSegmentSeq(ctx, "2026-03-02"); seq != 2 {
		t.Fatalf("seq after a recorded segment = %d, want 2", seq)
	}
	if list, err := s.ListArchivedSegments(ctx, ArchiveStatusVerified); err != nil || len(list) != 1 || list[0] != good {
		t.Fatalf("segments = %+v, %v", list, err)
	}
	if _, err := s.DeleteEventsByID(ctx, "2026-03-02", []string{"x"}); err != nil {
		t.Fatal(err)
	}
	if n, _ := s.PendingLateRows(ctx); n != 0 {
		t.Fatalf("pending after delete = %d", n)
	}
	if _, ok, _ := s.NextLateDay(ctx); ok {
		t.Fatal("late day reported with no rows left")
	}
}
