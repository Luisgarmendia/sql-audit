package store

import (
	"context"
	"database/sql"
	"path/filepath"
	"strings"
	"testing"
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
