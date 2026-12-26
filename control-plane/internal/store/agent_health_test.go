package store

import (
	"context"
	"database/sql"
	"path/filepath"
	"testing"
	"time"
)

func ptrOf[T any](v T) *T { return &v }

func TestReplaceAgentAuditHealth(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "h.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	at := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	if err := s.UpsertAgent(ctx, "ag1", "i1", "1.0", at); err != nil {
		t.Fatal(err)
	}
	if err := s.UpsertAgent(ctx, "ag2", "i2", "1.0", at); err != nil {
		t.Fatal(err)
	}
	newest := at.Add(-time.Minute)
	full := AuditHealth{
		Path: "a", AuditName: "SQLAudit", Enabled: ptrOf(true), StatusDesc: ptrOf("STARTED"),
		NewestEventAt: &newest, LagSeconds: ptrOf(int64(60)), DiskFreeBytes: ptrOf(int64(5)),
		DiskTotalBytes: ptrOf(int64(10)), LastErrorCode: ptrOf(int32(33224)), LastErrorMessage: ptrOf("missing"),
		ReadingMode: ReadingModePerFile, Notice: "1 registro de auditoría ilegible",
	}
	if err := s.ReplaceAgentAuditHealth(ctx, "ag1", []AuditHealth{full, {Path: "b"}}, at); err != nil {
		t.Fatal(err)
	}
	if err := s.ReplaceAgentAuditHealth(ctx, "ag2", []AuditHealth{{Path: "z"}}, at); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgentAuditHealth(ctx)
	if err != nil {
		t.Fatal(err)
	}
	rows := got["ag1"]
	if len(rows) != 2 || rows[0].Path != "a" || rows[1].Path != "b" {
		t.Fatalf("ag1 rows = %+v", rows)
	}
	r := rows[0]
	if r.AuditName != "SQLAudit" || *r.Enabled != true || *r.StatusDesc != "STARTED" || !r.NewestEventAt.Equal(newest) ||
		*r.LagSeconds != 60 || *r.DiskFreeBytes != 5 || *r.DiskTotalBytes != 10 || *r.LastErrorCode != 33224 ||
		*r.LastErrorMessage != "missing" || r.ReadingMode != ReadingModePerFile ||
		r.Notice != "1 registro de auditoría ilegible" || !r.ReportedAt.Equal(at) {
		t.Fatalf("round trip lost data: %+v", r)
	}
	if b := rows[1]; b.Enabled != nil || b.StatusDesc != nil || b.NewestEventAt != nil || b.LagSeconds != nil ||
		b.DiskFreeBytes != nil || b.DiskTotalBytes != nil || b.LastErrorCode != nil || b.LastErrorMessage != nil ||
		b.ReadingMode != ReadingModeUnknown || b.Notice != "" {
		t.Fatalf("unmeasured fields must stay nil/empty: %+v", b)
	}

	// A new report replaces the agent's rows: path a is gone, c is new, other agents are untouched.
	later := at.Add(time.Minute)
	if err := s.ReplaceAgentAuditHealth(ctx, "ag1", []AuditHealth{{Path: "b", LagSeconds: ptrOf(int64(7)), ReadingMode: ReadingModeFullScanFallback, Notice: "aviso b"}, {Path: "c"}}, later); err != nil {
		t.Fatal(err)
	}
	got, _ = s.ListAgentAuditHealth(ctx)
	rows = got["ag1"]
	if len(rows) != 2 || rows[0].Path != "b" || rows[1].Path != "c" || *rows[0].LagSeconds != 7 ||
		rows[0].ReadingMode != ReadingModeFullScanFallback || rows[0].Notice != "aviso b" || !rows[0].ReportedAt.Equal(later) {
		t.Fatalf("after replace ag1 rows = %+v", rows)
	}
	if len(got["ag2"]) != 1 {
		t.Fatalf("ag2 rows = %+v, want untouched", got["ag2"])
	}

	// An empty report clears the agent; a repeated path keeps the last one.
	if err := s.ReplaceAgentAuditHealth(ctx, "ag1", nil, later); err != nil {
		t.Fatal(err)
	}
	if err := s.ReplaceAgentAuditHealth(ctx, "ag2", []AuditHealth{{Path: "d", LagSeconds: ptrOf(int64(1))}, {Path: "d", LagSeconds: ptrOf(int64(2))}}, later); err != nil {
		t.Fatal(err)
	}
	got, _ = s.ListAgentAuditHealth(ctx)
	if len(got["ag1"]) != 0 || len(got["ag2"]) != 1 || *got["ag2"][0].LagSeconds != 2 {
		t.Fatalf("got = %+v", got)
	}
}

func TestAuditHealthNoticeMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema adds notice not null default empty", func(t *testing.T) {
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
		found, notNull, dflt := tableHasColumn(t, db, "agent_audit_health", "notice")
		if !found || !notNull || dflt != "''" {
			t.Fatalf("agent_audit_health.notice = found %v notnull %v default %q, want NOT NULL DEFAULT ''", found, notNull, dflt)
		}
	})
	t.Run("database at 0044 migrates rows with empty notice", func(t *testing.T) {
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
			if m.name >= "0045" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		at := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
		if _, err := db.ExecContext(ctx, `INSERT INTO agent_audit_health
			(agent_id, path, audit_name, reported_at) VALUES ('ag', 'p', 'A', ?)`, at.Format(timeLayout)); err != nil {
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
		if err != nil || len(got["ag"]) != 1 || got["ag"][0].Notice != "" {
			t.Fatalf("migrated health = %+v, %v; want empty notice", got, err)
		}
		if err := s.ReplaceAgentAuditHealth(ctx, "ag", []AuditHealth{{Path: "p", Notice: "1 registro ilegible"}}, at); err != nil {
			t.Fatal(err)
		}
		got, _ = s.ListAgentAuditHealth(ctx)
		if len(got["ag"]) != 1 || got["ag"][0].Notice != "1 registro ilegible" {
			t.Fatalf("replaced health = %+v, want stored notice", got["ag"])
		}
	})
}

func TestAgentHealthState(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "hs.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	if got, err := s.ListAgentHealthState(ctx); err != nil || len(got) != 0 {
		t.Fatalf("empty = %+v, %v", got, err)
	}
	at := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	notified := at.Add(time.Second)
	if err := s.SaveAgentHealthState(ctx, AgentHealthState{AgentID: "ag1", Status: "warn", ChangedAt: at, NotifiedAt: &notified}); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveAgentHealthState(ctx, AgentHealthState{AgentID: "ag2", Status: "ok", ChangedAt: at}); err != nil {
		t.Fatal(err)
	}
	// Upsert replaces the row of the same agent.
	later := at.Add(time.Hour)
	if err := s.SaveAgentHealthState(ctx, AgentHealthState{AgentID: "ag1", Status: "critical", ChangedAt: later}); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgentHealthState(ctx)
	if err != nil || len(got) != 2 {
		t.Fatalf("list = %+v, %v", got, err)
	}
	if g := got["ag1"]; g.Status != "critical" || !g.ChangedAt.Equal(later) || g.NotifiedAt != nil {
		t.Fatalf("ag1 = %+v", g)
	}
	if g := got["ag2"]; g.Status != "ok" || !g.ChangedAt.Equal(at) || g.NotifiedAt != nil {
		t.Fatalf("ag2 = %+v", g)
	}
}
