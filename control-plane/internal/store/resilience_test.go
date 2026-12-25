package store

import (
	"context"
	"database/sql"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestResilienceMigration0040(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema adds columns and tables", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "fresh.db")
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		defer db.Close()
		for _, col := range []string{"audit_files", "oldest_file_unix_ms", "total_file_bytes",
			"max_file_size_bytes", "max_rollover_files", "degraded_message"} {
			if found, nn, _ := tableHasColumn(t, db, "agent_audit_health", col); !found || nn {
				t.Fatalf("agent_audit_health.%s = found %v notnull %v, want nullable column", col, found, nn)
			}
		}
		for _, col := range []string{"instance_id", "file_name", "rows_delivered", "updated_at"} {
			if found, _, _ := tableHasColumn(t, db, "agent_file_counts", col); !found {
				t.Fatalf("agent_file_counts.%s missing", col)
			}
		}
		for _, col := range []string{"id", "instance_id", "period_start", "period_end", "event_count",
			"prev_hash", "hash", "created_at"} {
			if found, _, _ := tableHasColumn(t, db, "integrity_seals", col); !found {
				t.Fatalf("integrity_seals.%s missing", col)
			}
		}
		// Both new tables enforce their primary/unique keys.
		ts := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC).Format(timeLayout)
		if _, err := db.ExecContext(ctx, `INSERT INTO agent_file_counts (instance_id, file_name, rows_delivered, updated_at) VALUES ('i', 'f', 1, ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO agent_file_counts (instance_id, file_name, rows_delivered, updated_at) VALUES ('i', 'f', 2, ?)`, ts); err == nil {
			t.Fatal("agent_file_counts accepted a duplicate primary key")
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO integrity_seals (instance_id, period_start, period_end, event_count, prev_hash, hash, created_at) VALUES ('i', ?, ?, 1, 'p', 'h', ?)`, ts, ts, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO integrity_seals (instance_id, period_start, period_end, event_count, prev_hash, hash, created_at) VALUES ('i', ?, ?, 1, 'p', 'h', ?)`, ts, ts, ts); err == nil {
			t.Fatal("integrity_seals accepted a duplicate (instance_id, period_start, period_end)")
		}
	})

	t.Run("database at 0039 keeps health rows with new columns null", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "legacy.db")
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `CREATE TABLE schema_migrations (
			version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
			t.Fatal(err)
		}
		ms, err := loadMigrations()
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range ms {
			if m.name > "0039_baseline.sql" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		ts := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC).Format(timeLayout)
		if _, err := db.ExecContext(ctx, `INSERT INTO agent_audit_health
			(agent_id, path, audit_name, reported_at) VALUES ('ag', 'p', 'A', ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		got, err := s.ListAgentAuditHealth(ctx)
		if err != nil || len(got["ag"]) != 1 {
			t.Fatalf("legacy health = %+v, %v", got, err)
		}
		h := got["ag"][0]
		if h.Path != "p" || h.AuditName != "A" || h.AuditFiles != nil || h.OldestFileUnixMs != nil ||
			h.TotalFileBytes != nil || h.MaxFileSizeBytes != nil || h.MaxRolloverFiles != nil || h.DegradedMessage != nil {
			t.Fatalf("legacy health row = %+v", h)
		}
	})
}

func TestAuditHealthExtendedFieldsAndFileCounts(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "r.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	at := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	if err := s.UpsertAgent(ctx, "ag", "i1", "1.0", at); err != nil {
		t.Fatal(err)
	}
	full := AuditHealth{
		Path: "a", AuditName: "SQLAudit", Enabled: ptrOf(true), StatusDesc: ptrOf("STARTED"),
		AuditFiles: ptrOf(int64(3)), OldestFileUnixMs: ptrOf(int64(1234567890)),
		TotalFileBytes: ptrOf(int64(999)), MaxFileSizeBytes: ptrOf(int64(1 << 28)),
		MaxRolloverFiles: ptrOf(int64(50)), DegradedMessage: ptrOf("2 de 5 reglas aplican; reintento en 10 min"),
	}
	if err := s.ReplaceAgentAuditHealth(ctx, "ag", []AuditHealth{full, {Path: "b"}}, at); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgentAuditHealth(ctx)
	if err != nil {
		t.Fatal(err)
	}
	rows := got["ag"]
	if len(rows) != 2 {
		t.Fatalf("rows = %+v", rows)
	}
	r := rows[0]
	if *r.AuditFiles != 3 || *r.OldestFileUnixMs != 1234567890 || *r.TotalFileBytes != 999 ||
		*r.MaxFileSizeBytes != 1<<28 || *r.MaxRolloverFiles != 50 ||
		*r.DegradedMessage != "2 de 5 reglas aplican; reintento en 10 min" ||
		r.LastErrorCode != nil || r.LastErrorMessage != nil {
		t.Fatalf("extended health round trip = %+v", r)
	}
	if b := rows[1]; b.AuditFiles != nil || b.OldestFileUnixMs != nil || b.TotalFileBytes != nil ||
		b.MaxFileSizeBytes != nil || b.MaxRolloverFiles != nil || b.DegradedMessage != nil {
		t.Fatalf("absent extended fields must stay nil: %+v", b)
	}

	// File counts replace the whole instance, cap at 200 and ignore non-positive rows.
	files := make([]FileCount, 205)
	for i := range files {
		files[i] = FileCount{FileName: "file-" + threeDigits(i), RowsDelivered: int64(i + 1)}
	}
	files = append(files, FileCount{FileName: "zero", RowsDelivered: 0}, FileCount{FileName: "", RowsDelivered: 5})
	if err := s.ReplaceAgentFileCounts(ctx, "i1", files, at); err != nil {
		t.Fatal(err)
	}
	counts, err := s.ListAgentFileCounts(ctx, "i1")
	if err != nil {
		t.Fatal(err)
	}
	if len(counts) != 200 {
		t.Fatalf("stored file counts = %d, want cap 200", len(counts))
	}
	for _, c := range counts {
		if c.RowsDelivered <= 0 || c.FileName == "" {
			t.Fatalf("invalid stored count %+v", c)
		}
	}
	// Replace removes old files and is independent per instance.
	if err := s.ReplaceAgentFileCounts(ctx, "i2", []FileCount{{FileName: "other", RowsDelivered: 7}}, at); err != nil {
		t.Fatal(err)
	}
	if err := s.ReplaceAgentFileCounts(ctx, "i1", []FileCount{{FileName: "new", RowsDelivered: 9}}, at); err != nil {
		t.Fatal(err)
	}
	counts, _ = s.ListAgentFileCounts(ctx, "i1")
	if len(counts) != 1 || counts[0].FileName != "new" || counts[0].RowsDelivered != 9 {
		t.Fatalf("after replace i1 = %+v", counts)
	}
	other, _ := s.ListAgentFileCounts(ctx, "i2")
	if len(other) != 1 || other[0].FileName != "other" {
		t.Fatalf("i2 must be untouched, got %+v", other)
	}
	if err := s.ReplaceAgentFileCounts(ctx, "i1", nil, at); err != nil {
		t.Fatal(err)
	}
	counts, _ = s.ListAgentFileCounts(ctx, "i1")
	if len(counts) != 0 {
		t.Fatalf("empty replace must clear, got %+v", counts)
	}
}

func TestResilienceMigrationIndex(t *testing.T) {
	path := filepath.Join(t.TempDir(), "index.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var n int
	if err := db.QueryRowContext(context.Background(), "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_audit_events_instance_received'").Scan(&n); err != nil || n != 1 {
		t.Fatalf("idx_audit_events_instance_received count = %d, err=%v; want 1", n, err)
	}
}

func TestInsertIntegritySealChainConflict(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "seal-conflict.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	zero := strings.Repeat("0", 64)
	mk := func(start time.Time, prev, hash string) IntegritySeal {
		return IntegritySeal{InstanceID: "i1", PeriodStart: start, PeriodEnd: start.Add(time.Hour),
			EventCount: 1, PrevHash: prev, Hash: hash, CreatedAt: base}
	}
	inserted, err := s.InsertIntegritySeal(ctx, mk(base, zero, "h1"))
	if err != nil || !inserted {
		t.Fatalf("first insert inserted=%v err=%v", inserted, err)
	}
	inserted, err = s.InsertIntegritySeal(ctx, mk(base.Add(time.Hour), zero, "stale"))
	if err == nil && inserted {
		t.Fatal("stale prev_hash accepted")
	}
	seals, err := s.ListIntegritySeals(ctx, "i1", nil, nil)
	if err != nil || len(seals) != 1 {
		t.Fatalf("seals after stale insert = %+v, %v; want 1", seals, err)
	}
	inserted, err = s.InsertIntegritySeal(ctx, mk(base.Add(time.Hour), "h1", "h2"))
	if err != nil || !inserted {
		t.Fatalf("chained insert inserted=%v err=%v", inserted, err)
	}
	inserted, err = s.InsertIntegritySeal(ctx, mk(base.Add(time.Hour), "h1", "h2"))
	if err != nil || inserted {
		t.Fatalf("duplicate insert inserted=%v err=%v; want false nil", inserted, err)
	}
	inserted, err = s.InsertIntegritySeal(ctx, mk(base.Add(-time.Hour), zero, "old"))
	if err != nil || inserted {
		t.Fatalf("earlier out-of-order insert inserted=%v err=%v; want false nil", inserted, err)
	}
	seals, _ = s.ListIntegritySeals(ctx, "i1", nil, nil)
	if len(seals) != 2 || seals[0].Hash != "h1" || seals[1].Hash != "h2" {
		t.Fatalf("final seals = %+v", seals)
	}
}

func threeDigits(i int) string {
	return string([]byte{'0' + byte(i/100), '0' + byte((i/10)%10), '0' + byte(i%10)})
}
