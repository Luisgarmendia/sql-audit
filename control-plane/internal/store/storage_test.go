package store

import (
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func openStorageTemp(t *testing.T) (*Store, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "audit.db")
	s, err := Open(path)
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s, path
}

func storageEvent(id string, seq uint64, at time.Time) Event {
	return Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver",
		Category: "dml", Action: "SELECT", Principal: "sa", Success: true, Severity: "info",
		SessionID: "s", SequenceNo: seq, Raw: "{}",
	}
}

func TestRetentionSettingsRoundTrip(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	path := filepath.Join(dir, "audit.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()

	var n int
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'settings'`).Scan(&n); err != nil || n != 1 {
		t.Fatalf("settings table count = %d, err %v", n, err)
	}
	if got, err := s.RetentionDays(ctx); err != nil || got != DefaultRetentionDays {
		t.Fatalf("fresh retention days = %d, %v; want %d", got, err, DefaultRetentionDays)
	}
	for _, days := range []int{0, 30, 365} {
		if err := s.SetRetentionDays(ctx, days); err != nil {
			t.Fatalf("set %d: %v", days, err)
		}
		if got, err := s.RetentionDays(ctx); err != nil || got != days {
			t.Fatalf("get after set %d = %d, %v", days, got, err)
		}
	}
	if err := s.SetRetentionDays(ctx, -1); err == nil {
		t.Fatal("set negative retention days must fail")
	}
	if got, err := s.RetentionDays(ctx); err != nil || got != 365 {
		t.Fatalf("rejected set changed retention days: %d, %v", got, err)
	}
	if err := s.SeedRetentionDays(ctx, 99); err != nil {
		t.Fatal(err)
	}
	if got, err := s.RetentionDays(ctx); err != nil || got != 365 {
		t.Fatalf("seed overwrote existing value: %d, %v", got, err)
	}

	path2 := filepath.Join(dir, "second.db")
	s2, err := Open(path2)
	if err != nil {
		t.Fatal(err)
	}
	defer s2.Close()
	if err := s2.SeedRetentionDays(ctx, 45); err != nil {
		t.Fatal(err)
	}
	if got, err := s2.RetentionDays(ctx); err != nil || got != 45 {
		t.Fatalf("seeded retention days = %d, %v; want 45", got, err)
	}
	if err := s2.SeedRetentionDays(ctx, 7); err != nil {
		t.Fatal(err)
	}
	if got, err := s2.RetentionDays(ctx); err != nil || got != 45 {
		t.Fatalf("second seed overwrote value: %d, %v", got, err)
	}
}

func TestDeleteEventsBeforeBatches(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	cutoff := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	var events []Event
	seq := uint64(1)
	for i := 0; i < 12; i++ {
		events = append(events, storageEvent("old"+string(rune('a'+i)), seq, cutoff.Add(-time.Duration(12-i)*time.Minute)))
		seq++
	}
	events = append(events,
		storageEvent("boundary", seq, cutoff),
		storageEvent("new1", seq+1, cutoff.Add(time.Minute)),
		storageEvent("new2", seq+2, cutoff.Add(2*time.Minute)),
	)
	if accepted, duplicates, rejected, err := s.InsertBatch(ctx, events); err != nil || accepted != len(events) || duplicates != 0 || rejected != 0 {
		t.Fatalf("seed batch = %d/%d/%d err %v", accepted, duplicates, rejected, err)
	}

	deleted, err := s.DeleteEventsBefore(ctx, cutoff, 5)
	if err != nil {
		t.Fatal(err)
	}
	if deleted != 12 {
		t.Fatalf("deleted = %d, want 12", deleted)
	}
	evs, total, err := s.QueryEvents(ctx, EventFilter{Limit: MaxEventLimit})
	if err != nil {
		t.Fatal(err)
	}
	if total != 3 || len(evs) != 3 {
		t.Fatalf("remaining = %d/%d, want 3", total, len(evs))
	}
	for _, e := range evs {
		if e.OccurredAt.Before(cutoff) {
			t.Fatalf("old event survived: %s at %s", e.ID, e.OccurredAt)
		}
	}
	deleted, err = s.DeleteEventsBefore(ctx, cutoff, 5)
	if err != nil || deleted != 0 {
		t.Fatalf("second delete = %d, %v; want 0", deleted, err)
	}
}

func TestStorageStats(t *testing.T) {
	ctx := context.Background()
	s, path := openStorageTemp(t)
	events, dbBytes, walBytes, oldest, newest, err := s.StorageStats(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if events != 0 || oldest != nil || newest != nil {
		t.Fatalf("empty stats events=%d oldest=%v newest=%v", events, oldest, newest)
	}
	if dbBytes <= 0 {
		t.Fatalf("fresh db bytes = %d, want > 0", dbBytes)
	}
	if walInfo, statErr := os.Stat(path + "-wal"); statErr == nil {
		if walBytes != walInfo.Size() {
			t.Fatalf("empty stats wal bytes = %d, want %d", walBytes, walInfo.Size())
		}
	} else if os.IsNotExist(statErr) {
		if walBytes != 0 {
			t.Fatalf("empty stats wal bytes = %d, want 0", walBytes)
		}
	} else {
		t.Fatal(statErr)
	}

	tOld := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	tNew := time.Date(2026, 2, 3, 4, 5, 6, 0, time.UTC)
	if _, _, _, err := s.InsertBatch(ctx, []Event{
		storageEvent("e2", 2, tNew),
		storageEvent("e1", 1, tOld),
		storageEvent("e3", 3, tOld.Add(time.Hour)),
	}); err != nil {
		t.Fatal(err)
	}
	events, dbBytes, walBytes, oldest, newest, err = s.StorageStats(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if events != 3 {
		t.Fatalf("events = %d, want 3", events)
	}
	if oldest == nil || !oldest.Equal(tOld) || newest == nil || !newest.Equal(tNew) {
		t.Fatalf("oldest=%v newest=%v, want %v / %v", oldest, newest, tOld, tNew)
	}
	dbInfo, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if dbBytes != dbInfo.Size() {
		t.Fatalf("db bytes = %d, want %d", dbBytes, dbInfo.Size())
	}
	walInfo, err := os.Stat(path + "-wal")
	if err != nil {
		t.Fatal(err)
	}
	if walBytes != walInfo.Size() {
		t.Fatalf("wal bytes = %d, want %d", walBytes, walInfo.Size())
	}
	if err := s.Checkpoint(ctx); err != nil {
		t.Fatalf("checkpoint: %v", err)
	}
	if info, err := os.Stat(path + "-wal"); err == nil && info.Size() != 0 {
		t.Fatalf("wal not truncated by checkpoint: %d", info.Size())
	} else if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
}

func TestSnapshotToProducesReadableDB(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	base := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	if _, _, _, err := s.InsertBatch(ctx, []Event{
		storageEvent("a", 1, base),
		storageEvent("b", 2, base.Add(time.Second)),
	}); err != nil {
		t.Fatal(err)
	}
	snapPath := filepath.Join(t.TempDir(), "snapshot.db")
	if err := s.SnapshotTo(snapPath); err != nil {
		t.Fatalf("snapshot: %v", err)
	}
	info, err := os.Stat(snapPath)
	if err != nil || info.Size() == 0 {
		t.Fatalf("snapshot file missing/empty: %v, %v", info, err)
	}
	snap, err := Open(snapPath)
	if err != nil {
		t.Fatalf("open snapshot: %v", err)
	}
	defer snap.Close()
	evs, total, err := snap.QueryEvents(ctx, EventFilter{Limit: MaxEventLimit})
	if err != nil {
		t.Fatal(err)
	}
	if total != 2 || len(evs) != 2 {
		t.Fatalf("snapshot events = %d/%d, want 2", total, len(evs))
	}
	if evs[0].ID != "b" || evs[1].ID != "a" {
		t.Fatalf("snapshot ids = %s,%s", evs[0].ID, evs[1].ID)
	}
}
