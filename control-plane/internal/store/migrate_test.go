package store

import (
	"context"
	"database/sql"
	"encoding/hex"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestFollowedObjectTypeMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has object_type default table with check", func(t *testing.T) {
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
		found, nn, dflt := tableHasColumn(t, db, "followed_tables", "object_type")
		if !found || !nn || !strings.Contains(dflt, "'table'") {
			t.Fatalf("followed_tables.object_type = found %v notnull %v default %q, want NOT NULL DEFAULT 'table'", found, nn, dflt)
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO followed_tables
			(instance_id, database_name, schema_name, table_name, actions, created_at, updated_at)
			VALUES ('i', 'd', 's', 't', '', ?, ?)`, ts, ts); err != nil {
			t.Fatal(err)
		}
		var ot string
		if err := db.QueryRowContext(ctx, `SELECT object_type FROM followed_tables WHERE table_name = 't'`).Scan(&ot); err != nil || ot != "table" {
			t.Fatalf("default object_type = %q, %v; want table", ot, err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO followed_tables
			(instance_id, database_name, schema_name, table_name, object_type, actions, created_at, updated_at)
			VALUES ('i', 'd', 's', 'v', 'view', '', ?, ?)`, ts, ts); err == nil {
			t.Fatal("invalid object_type accepted by the check constraint")
		}
	})
	t.Run("database at 0036 keeps followed rules as tables", func(t *testing.T) {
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
		applied := 0
		for _, m := range ms {
			if m.name >= "0037" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
			applied++
		}
		if applied == 0 || ms[applied-1].name != "0036_exclusion_conditions.sql" {
			t.Fatal("migrations must include 0036_exclusion_conditions.sql as a prefix")
		}
		if found, _, _ := tableHasColumn(t, db, "followed_tables", "object_type"); found {
			t.Fatal("0036 schema already has object_type")
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO followed_tables
			(instance_id, database_name, schema_name, table_name, actions, label, created_at, updated_at)
			VALUES ('inst1', 'orders', 'dbo', 'customers', 'SELECT,UPDATE', 'vip', ?, ?)`, ts, ts); err != nil {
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
		rows, err := s.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
		if err != nil {
			t.Fatal(err)
		}
		if len(rows) != 1 || rows[0].ObjectType != FollowedObjectTable || rows[0].Label != "vip" ||
			len(rows[0].Actions) != 2 || rows[0].Actions[0] != "SELECT" || rows[0].Actions[1] != "UPDATE" {
			t.Fatalf("migrated followed table = %+v, want legacy table rule with object_type table", rows)
		}
	})
}

func TestIncidentActivityMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has attribution columns and notes table", func(t *testing.T) {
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
		for _, col := range []string{"acknowledged_by", "acknowledged_at", "resolved_by", "resolved_at"} {
			if found, nn, _ := tableHasColumn(t, db, "alarm_incidents", col); !found || nn {
				t.Fatalf("alarm_incidents.%s = found %v notnull %v, want nullable column", col, found, nn)
			}
		}
		for _, col := range []string{"id", "incident_id", "author", "text", "created_at"} {
			if found, nn, _ := tableHasColumn(t, db, "incident_notes", col); !found || !nn && col != "id" {
				t.Fatalf("incident_notes.%s = found %v notnull %v", col, found, nn)
			}
		}
	})

	t.Run("database at the previous version keeps incidents with NULL attribution", func(t *testing.T) {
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
		applied := 0
		for _, m := range ms {
			if m.name > "0016_incident_activity.sql" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
			applied++
		}
		if applied == 0 || ms[applied-1].name != "0016_incident_activity.sql" {
			t.Fatal("migrations must include 0016_incident_activity.sql as a prefix")
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO alarm_rules
			(id, name, filter, group_by, threshold, window_seconds, notify_channel, notify_target, enabled, created_at)
			VALUES ('r', 'legacy', '{}', '["principal"]', 1, 60, 'log', '', 1, ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO alarm_incidents
			(id, rule_id, group_key, status, event_count, opened_at, last_event_at, closed_at)
			VALUES ('inc', 'r', '{}', ?, 3, ?, ?, ?)`, IncidentResolved, ts, ts, ts); err != nil {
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
		inc, err := s.GetIncident(ctx, "inc")
		if err != nil || inc.EventCount != 3 || inc.Status != IncidentResolved || inc.ClosedAt == nil {
			t.Fatalf("legacy incident = %+v, %v", inc, err)
		}
		if inc.AcknowledgedBy != nil || inc.AcknowledgedAt != nil || inc.ResolvedBy != nil || inc.ResolvedAt != nil {
			t.Fatalf("legacy attribution = %+v, want all nil", inc)
		}
		notes, err := s.ListIncidentNotes(ctx, "inc")
		if err != nil || len(notes) != 0 {
			t.Fatalf("legacy notes = %+v, %v", notes, err)
		}
	})
}

func TestAgentAuditHealthMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has the table", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "fresh.db")
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		got, err := s.ListAgentAuditHealth(ctx)
		if err != nil || len(got) != 0 {
			t.Fatalf("fresh health = %+v, %v", got, err)
		}
	})
	t.Run("database at the previous version keeps agents with unknown health", func(t *testing.T) {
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
			if m.name >= "0017" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO instances (id, name, engine, host, port, created_at)
			VALUES ('i1', 'i1', 'sqlserver', '', 0, ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO agents (id, instance_id, version, status, last_seen_at, created_at)
			VALUES ('ag1', 'i1', '1.0', 'online', ?, ?)`, ts, ts); err != nil {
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
		agents, err := s.ListAgents(ctx)
		if err != nil || len(agents) != 1 || agents[0].ID != "ag1" {
			t.Fatalf("agents = %+v, %v", agents, err)
		}
		got, err := s.ListAgentAuditHealth(ctx)
		if err != nil || len(got["ag1"]) != 0 {
			t.Fatalf("legacy health = %+v, %v", got, err)
		}
	})
}

func TestAgentHealthStateMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has the table", func(t *testing.T) {
		s, err := Open(filepath.Join(t.TempDir(), "fresh.db"))
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if got, err := s.ListAgentHealthState(ctx); err != nil || len(got) != 0 {
			t.Fatalf("fresh state = %+v, %v", got, err)
		}
	})
	t.Run("database at 0017 gains the table and keeps its agents", func(t *testing.T) {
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
			if m.name >= "0018" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO instances (id, name, engine, host, port, created_at)
			VALUES ('i1', 'i1', 'sqlserver', '', 0, ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO agents (id, instance_id, version, status, last_seen_at, created_at)
			VALUES ('ag1', 'i1', '1.0', 'online', ?, ?)`, ts, ts); err != nil {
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
		if agents, err := s.ListAgents(ctx); err != nil || len(agents) != 1 {
			t.Fatalf("agents = %+v, %v", agents, err)
		}
		if got, err := s.ListAgentHealthState(ctx); err != nil || len(got) != 0 {
			t.Fatalf("legacy state = %+v, %v", got, err)
		}
	})
}

func TestAgentSpecStateMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has the table", func(t *testing.T) {
		s, err := Open(filepath.Join(t.TempDir(), "fresh.db"))
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if got, err := s.ListAgentSpecState(ctx); err != nil || len(got) != 0 {
			t.Fatalf("fresh state = %+v, %v", got, err)
		}
	})
	t.Run("database at 0020 gains the table and keeps its agents", func(t *testing.T) {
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
			if m.name > "0020_notification_deliveries.sql" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO instances (id, name, engine, host, port, created_at)
			VALUES ('i1', 'i1', 'sqlserver', '', 0, ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO agents (id, instance_id, version, status, last_seen_at, created_at)
			VALUES ('ag1', 'i1', '1.0', 'online', ?, ?)`, ts, ts); err != nil {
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
		if agents, err := s.ListAgents(ctx); err != nil || len(agents) != 1 {
			t.Fatalf("agents = %+v, %v", agents, err)
		}
		if got, err := s.ListAgentSpecState(ctx); err != nil || len(got) != 0 {
			t.Fatalf("legacy spec state = %+v, %v", got, err)
		}
	})
}

func TestIncidentContinuationMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has the continuation columns", func(t *testing.T) {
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
		for _, col := range []string{"cleared_at", "escalated_at"} {
			if found, nn, _ := tableHasColumn(t, db, "alarm_incidents", col); !found || nn {
				t.Fatalf("alarm_incidents.%s = found %v notnull %v, want nullable column", col, found, nn)
			}
		}
	})
	t.Run("database at 0024 keeps incidents with NULL continuation", func(t *testing.T) {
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
			if m.version > 24 {
				continue
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO alarm_rules
			(id, name, filter, group_by, threshold, window_seconds, notify_channel, notify_target, enabled, created_at)
			VALUES ('r', 'legacy', '{}', '["principal"]', 1, 60, 'log', '', 1, ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO alarm_incidents
			(id, rule_id, group_key, status, event_count, opened_at, last_event_at, closed_at)
			VALUES ('inc', 'r', '{}', ?, 3, ?, ?, ?)`, IncidentResolved, ts, ts, ts); err != nil {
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
		inc, err := s.GetIncident(ctx, "inc")
		if err != nil || inc.EventCount != 3 || inc.Status != IncidentResolved {
			t.Fatalf("legacy incident = %+v, %v", inc, err)
		}
		if inc.ClearedAt != nil || inc.EscalatedAt != nil {
			t.Fatalf("legacy continuation = cleared %v escalated %v, want nil", inc.ClearedAt, inc.EscalatedAt)
		}
	})
}

func TestReportDecisionsMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has the decisions table", func(t *testing.T) {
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
		for _, col := range []string{"id", "scope", "subject", "range_from", "range_to", "status", "comment", "author", "created_at"} {
			if found, _, _ := tableHasColumn(t, db, "report_decisions", col); !found {
				t.Fatalf("report_decisions.%s missing", col)
			}
		}
	})

	t.Run("database at 0025 keeps its data and gains the table", func(t *testing.T) {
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
		applied := 0
		for _, m := range ms {
			if m.name > "0025_incident_continuation.sql" {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
			applied++
		}
		if applied == 0 || ms[applied-1].name != "0025_incident_continuation.sql" {
			t.Fatal("migrations must include 0025_incident_continuation.sql as a prefix")
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO audit_events
			(id, occurred_at, received_at, instance_id, engine, category, action, principal, success, severity, session_id, sequence_no, raw)
			VALUES ('e1', ?, ?, 'i1', 'sql_server', 'login', 'LOGIN_SUCCESS', 'alice', 1, 'info', 's1', 1, '{}')`, ts, ts); err != nil {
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
		if _, total, err := s.ListReportDecisions(ctx, ReportDecisionFilter{}); err != nil || total != 0 {
			t.Fatalf("new decisions = %d, %v, want empty", total, err)
		}
		ev, err := s.EventByID(ctx, "e1")
		if err != nil || ev.Principal != "alice" {
			t.Fatalf("legacy event = %+v, %v", ev, err)
		}
	})
}

// openMigrationDBAt creates a database migrated up to the named migration
// (inclusive) and returns the raw handle and path.
func openMigrationDBAt(t *testing.T, last string) (*sql.DB, string) {
	t.Helper()
	ctx := context.Background()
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
	applied := false
	for _, m := range ms {
		if m.name > last {
			break
		}
		if err := applyMigration(ctx, db, m); err != nil {
			t.Fatal(err)
		}
		applied = true
	}
	if !applied {
		t.Fatalf("no migrations up to %s", last)
	}
	return db, path
}

func insertLegacyEvent(t *testing.T, db *sql.DB, e Event) {
	t.Helper()
	if _, err := db.ExecContext(context.Background(), insertEventSQL, eventInsertArgs(e)...); err != nil {
		t.Fatalf("insert legacy event %s: %v", e.ID, err)
	}
}

func TestConsoleSecurityMigration0047(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema adds api_tokens and admin_audit tables", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "fresh.db")
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if found, _, _ := tableHasColumn(t, s.db, "api_tokens", "id"); !found {
			t.Fatal("api_tokens.id missing")
		}
		for _, col := range []string{"name", "scope", "token_hash", "created_by", "created_at"} {
			if found, nn, _ := tableHasColumn(t, s.db, "api_tokens", col); !found || !nn {
				t.Fatalf("api_tokens.%s = found %v notnull %v, want NOT NULL", col, found, nn)
			}
		}
		for _, col := range []string{"expires_at", "revoked_at", "last_used_at"} {
			if found, nn, _ := tableHasColumn(t, s.db, "api_tokens", col); !found || nn {
				t.Fatalf("api_tokens.%s = found %v notnull %v, want nullable", col, found, nn)
			}
		}
		for _, col := range []string{"id", "at", "actor", "method", "path", "status"} {
			if found, _, _ := tableHasColumn(t, s.db, "admin_audit", col); !found {
				t.Fatalf("admin_audit.%s missing", col)
			}
		}
		var name string
		if err := s.db.QueryRowContext(ctx, `SELECT name FROM schema_migrations WHERE version = 47`).Scan(&name); err != nil || name != "0047_console_security.sql" {
			t.Fatalf("migration 47 = %q, %v; want 0047_console_security.sql", name, err)
		}
		var idx int
		if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_admin_audit_at'`).Scan(&idx); err != nil || idx != 1 {
			t.Fatalf("idx_admin_audit_at count = %d, %v; want 1", idx, err)
		}
	})
	t.Run("database at 0046 keeps sessions and gains the new tables", func(t *testing.T) {
		db, path := openMigrationDBAt(t, "0046_event_recovery.sql")
		created := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
		if _, err := db.ExecContext(ctx, `INSERT INTO auth_sessions
			(token_hash, username, display_name, role, created_at, expires_at, last_seen_at)
			VALUES ('legacyhash', 'alice', 'Alice Admin', 'admin', ?, ?, ?)`,
			created.Format(timeLayout), created.Add(time.Hour).Format(timeLayout), created.Format(timeLayout)); err != nil {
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
		sess, err := s.SessionByHash(ctx, "legacyhash")
		if err != nil || sess.Username != "alice" || sess.Role != "admin" {
			t.Fatalf("legacy session = %+v, %v", sess, err)
		}
		for _, table := range []string{"api_tokens", "admin_audit"} {
			var n int
			if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM `+table).Scan(&n); err != nil || n != 0 {
				t.Fatalf("%s count = %d, %v; want 0", table, n, err)
			}
		}
	})
}

func TestEventRecoveryMigration0046(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema adds recovered and source_key with index", func(t *testing.T) {
		s, err := Open(filepath.Join(t.TempDir(), "fresh.db"))
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		found, notNull, dflt := tableHasColumn(t, s.db, "audit_events", "recovered")
		if !found || !notNull || dflt != "0" {
			t.Fatalf("audit_events.recovered = found %v notnull %v default %q, want NOT NULL DEFAULT 0", found, notNull, dflt)
		}
		found, notNull, _ = tableHasColumn(t, s.db, "audit_events", "source_key")
		if !found || notNull {
			t.Fatalf("audit_events.source_key = found %v notnull %v, want nullable", found, notNull)
		}
		var n int
		if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_audit_events_instance_source_key'`).Scan(&n); err != nil || n != 1 {
			t.Fatalf("idx_audit_events_instance_source_key count = %d, err %v; want 1", n, err)
		}
		rows, err := s.db.QueryContext(ctx, `EXPLAIN QUERY PLAN
			SELECT source_key, COUNT(*) FROM audit_events WHERE instance_id = ? AND source_key IN (?, ?) GROUP BY source_key`, "i1", "a", "b")
		if err != nil {
			t.Fatal(err)
		}
		defer rows.Close()
		var details []string
		for rows.Next() {
			var id, parent, notUsed int64
			var detail string
			if err := rows.Scan(&id, &parent, &notUsed, &detail); err != nil {
				t.Fatal(err)
			}
			details = append(details, detail)
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
		if plan := strings.Join(details, " | "); !strings.Contains(plan, "idx_audit_events_instance_source_key") {
			t.Fatalf("source key lookup plan %q does not use idx_audit_events_instance_source_key", plan)
		}
		var name string
		if err := s.db.QueryRowContext(ctx, `SELECT name FROM schema_migrations WHERE version = 46`).Scan(&name); err != nil || name != "0046_event_recovery.sql" {
			t.Fatalf("migration 46 = %q, %v", name, err)
		}
	})

	t.Run("database at 0045 backfills position and content keys", func(t *testing.T) {
		db, path := openMigrationDBAt(t, "0045_audit_health_notice.sql")
		at := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
		str := func(v string) *string { return &v }
		mk := func(id string, seq uint64, raw string) Event {
			return Event{
				ID: id, OccurredAt: at, ReceivedAt: at.Add(time.Minute), InstanceID: "i1",
				Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice",
				ClientHost: str("10.0.0.1"), Success: false, Severity: "high", SessionID: "s1",
				SequenceNo: seq, Raw: raw,
			}
		}
		posNum := `{"file_name":"audit_01.sqlaudit","audit_file_offset":100,"sequence_number":7}`
		posStr := `{"file_name":"audit_01.sqlaudit","audit_file_offset":"000100","sequence_number":"007"}`
		posUni := `{"file_name":"C:\\Audit\\ñandú.sqlaudit","audit_file_offset":0,"sequence_number":0}`
		full := mk("fallback-full", 4, `{}`)
		full.DatabaseName = str("db1")
		full.ObjectName = str("dbo.t")
		full.ApplicationName = str("SSMS")
		full.Statement = str("SELECT 1")
		invalid := mk("fallback-invalid", 5, `not json`)
		invalid.DatabaseName, invalid.ClientHost, invalid.ObjectName = nil, nil, nil
		invalid.ApplicationName, invalid.Statement = nil, nil
		badOffset := mk("fallback-bad-offset", 6, `{"file_name":"f","audit_file_offset":"abc","sequence_number":1}`)
		badOffset.ClientHost = str("")
		badOffset.DatabaseName, badOffset.ObjectName = str(""), str("")
		badOffset.ApplicationName, badOffset.Statement = str(""), str("")
		longNumber := mk("fallback-long-number", 7, `{"file_name":"f","audit_file_offset":1000000000000000000,"sequence_number":1}`)
		nullDB := mk("fallback-null-db", 8, `{}`)
		nullDB.DatabaseName = nil
		emptyDB := mk("fallback-empty-db", 9, `{}`)
		emptyDB.DatabaseName = str("")
		legacy := []Event{
			mk("pos-num", 1, posNum), mk("pos-str", 2, posStr), mk("pos-unicode", 3, posUni),
			full, invalid, badOffset, longNumber, nullDB, emptyDB,
		}
		for _, e := range legacy {
			insertLegacyEvent(t, db, e)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()

		wantPosition := map[string]string{
			"pos-num":     "p:" + hex.EncodeToString([]byte("audit_01.sqlaudit")) + ":100:7",
			"pos-str":     "p:" + hex.EncodeToString([]byte("audit_01.sqlaudit")) + ":100:7",
			"pos-unicode": "p:" + hex.EncodeToString([]byte("C:\\Audit\\ñandú.sqlaudit")) + ":0:0",
		}
		keys := map[string]string{}
		for _, legacyEvent := range legacy {
			var recovered int
			var key sql.NullString
			if err := s.db.QueryRowContext(ctx, `SELECT recovered, source_key FROM audit_events WHERE id = ?`, legacyEvent.ID).Scan(&recovered, &key); err != nil {
				t.Fatal(err)
			}
			if recovered != 0 || !key.Valid {
				t.Fatalf("legacy %s = recovered %d source_key %v, want 0 and non-null", legacyEvent.ID, recovered, key)
			}
			ev, err := s.EventByID(ctx, legacyEvent.ID)
			if err != nil {
				t.Fatal(err)
			}
			if got, want := key.String, eventSourceKey(ev); got != want {
				t.Fatalf("legacy %s source_key = %q, Go builder %q", legacyEvent.ID, got, want)
			}
			if want, ok := wantPosition[legacyEvent.ID]; ok {
				if key.String != want {
					t.Fatalf("legacy %s source_key = %q, want %q", legacyEvent.ID, key.String, want)
				}
			} else if !strings.HasPrefix(key.String, "c:") {
				t.Fatalf("legacy %s source_key = %q, want content key", legacyEvent.ID, key.String)
			}
			keys[legacyEvent.ID] = key.String
		}
		if keys["pos-num"] != keys["pos-str"] {
			t.Fatalf("numeric and string positions differ: %q vs %q", keys["pos-num"], keys["pos-str"])
		}
		if keys["fallback-null-db"] == keys["fallback-empty-db"] {
			t.Fatal("content key does not distinguish NULL database_name from empty string")
		}
	})
}

func TestMFAMigration0048(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema adds mfa_enrollments", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "fresh.db")
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		for col, tc := range map[string]struct {
			found, notNull bool
			dflt           string
		}{
			"username":        {found: true, notNull: false},
			"secret":          {found: true, notNull: true},
			"pending":         {found: true, notNull: true, dflt: "0"},
			"recovery_hashes": {found: true, notNull: true, dflt: "[]"},
			"last_step":       {found: true, notNull: true, dflt: "0"},
			"created_at":      {found: true, notNull: true},
			"confirmed_at":    {found: true, notNull: false},
		} {
			found, nn, dflt := tableHasColumn(t, s.db, "mfa_enrollments", col)
			if found != tc.found || nn != tc.notNull {
				t.Fatalf("mfa_enrollments.%s = found %v notnull %v, want found %v notnull %v", col, found, nn, tc.found, tc.notNull)
			}
			if tc.dflt != "" && !strings.Contains(dflt, tc.dflt) {
				t.Fatalf("mfa_enrollments.%s default = %q, want %q", col, dflt, tc.dflt)
			}
		}
		var name string
		if err := s.db.QueryRowContext(ctx, `SELECT name FROM schema_migrations WHERE version = 48`).Scan(&name); err != nil || name != "0048_mfa.sql" {
			t.Fatalf("migration 48 = %q, %v; want 0048_mfa.sql", name, err)
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := s.db.ExecContext(ctx, `INSERT INTO mfa_enrollments (username, secret, created_at) VALUES ('u', 's', ?)`, ts); err != nil {
			t.Fatal(err)
		}
		var pending, lastStep int
		var hashes string
		var confirmed sql.NullString
		if err := s.db.QueryRowContext(ctx, `SELECT pending, recovery_hashes, last_step, confirmed_at FROM mfa_enrollments WHERE username = 'u'`).
			Scan(&pending, &hashes, &lastStep, &confirmed); err != nil {
			t.Fatal(err)
		}
		if pending != 0 || hashes != "[]" || lastStep != 0 || confirmed.Valid {
			t.Fatalf("defaults pending=%d hashes=%q last_step=%d confirmed=%v", pending, hashes, lastStep, confirmed)
		}
	})
	t.Run("database at 0047 keeps security data and gains the table", func(t *testing.T) {
		db, path := openMigrationDBAt(t, "0047_console_security.sql")
		created := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
		if _, err := db.ExecContext(ctx, `INSERT INTO auth_sessions
			(token_hash, username, display_name, role, created_at, expires_at, last_seen_at)
			VALUES ('legacyhash', 'alice', 'Alice Admin', 'admin', ?, ?, ?)`,
			created.Format(timeLayout), created.Add(time.Hour).Format(timeLayout), created.Format(timeLayout)); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO api_tokens
			(id, name, scope, token_hash, created_by, created_at)
			VALUES ('tok1', 'ops', 'admin', 'hash1', 'admin', ?)`, created.Format(timeLayout)); err != nil {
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
		sess, err := s.SessionByHash(ctx, "legacyhash")
		if err != nil || sess.Username != "alice" || sess.Role != "admin" {
			t.Fatalf("legacy session = %+v, %v", sess, err)
		}
		tok, err := s.APITokenByHash(ctx, "hash1")
		if err != nil || tok.Name != "ops" {
			t.Fatalf("legacy api token = %+v, %v", tok, err)
		}
		var n int
		if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM mfa_enrollments`).Scan(&n); err != nil || n != 0 {
			t.Fatalf("mfa_enrollments count = %d, %v; want 0", n, err)
		}
	})
}
