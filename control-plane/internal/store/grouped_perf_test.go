package store

import (
	"context"
	"path/filepath"
	"testing"
	"time"
)

func TestGroupedPerfMigration0049(t *testing.T) {
	ctx := context.Background()
	indexes := []string{"idx_audit_events_occurred_seq_id", "idx_audit_events_instance_occurred_session"}
	t.Run("fresh schema adds grouped performance indexes", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "fresh.db")
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		var name string
		if err := s.db.QueryRowContext(ctx, `SELECT name FROM schema_migrations WHERE version = 49`).Scan(&name); err != nil || name != "0049_grouped_perf.sql" {
			t.Fatalf("migration 49 = %q, %v; want 0049_grouped_perf.sql", name, err)
		}
		for _, idx := range indexes {
			var n int
			if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?`, idx).Scan(&n); err != nil || n != 1 {
				t.Fatalf("%s count = %d, %v; want 1", idx, n, err)
			}
		}
	})
	t.Run("database at 0048 keeps events and gains the indexes", func(t *testing.T) {
		db, path := openMigrationDBAt(t, "0048_mfa.sql")
		at := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
		insertLegacyEvent(t, db, Event{
			ID: "e1", OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: "dml", Action: "SELECT", Principal: "alice", Success: true, Severity: "info",
			SessionID: "s1", SequenceNo: 1, Raw: "{}",
		})
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		var n int
		if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events`).Scan(&n); err != nil || n != 1 {
			t.Fatalf("events after migration = %d, %v; want 1", n, err)
		}
		for _, idx := range indexes {
			if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?`, idx).Scan(&n); err != nil || n != 1 {
				t.Fatalf("%s count = %d, %v; want 1", idx, n, err)
			}
		}
	})
}
