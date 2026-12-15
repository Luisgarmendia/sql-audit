package store_test

import (
	"context"
	"database/sql"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func instanceColumns(t *testing.T, path string) map[string]bool {
	t.Helper()
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Query(`PRAGMA table_info(instances)`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	cols := map[string]bool{}
	for rows.Next() {
		var (
			cid       int
			name, typ string
			notNull   int
			dflt      sql.NullString
			pk        int
		)
		if err := rows.Scan(&cid, &name, &typ, &notNull, &dflt, &pk); err != nil {
			t.Fatal(err)
		}
		cols[name] = true
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return cols
}

func assertFactoryColumns(t *testing.T, path string) {
	t.Helper()
	cols := instanceColumns(t, path)
	for _, want := range []string{
		"id", "name", "engine", "host", "port", "created_at",
		"environment", "sql_username", "sql_password_enc", "categories", "updated_at",
	} {
		if !cols[want] {
			t.Errorf("instances column %q missing; got %v", want, cols)
		}
	}
}

func TestMigration0002AppliesOnFreshDB(t *testing.T) {
	s, path := openTemp(t)
	assertFactoryColumns(t, path)
	if err := s.Insert(context.Background(), event("e1", "i1", nil, 1)); err != nil {
		t.Fatalf("insert after migration: %v", err)
	}
}

// TestMigration0002UpgradesExisting0001DB simulates a database created before
// migration 0002 existed: only 0001 is recorded as applied, with a legacy
// instance row, and opening it must apply 0002 without losing data.
func TestMigration0002UpgradesExisting0001DB(t *testing.T) {
	path := filepath.Join(t.TempDir(), "legacy.db")
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	initSQL, err := os.ReadFile(filepath.Join("migrations", "0001_init.sql"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(string(initSQL)); err != nil {
		t.Fatalf("apply 0001: %v", err)
	}
	if _, err := db.Exec(`CREATE TABLE schema_migrations (
		version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO schema_migrations (version, name, applied_at)
		VALUES (1, '0001_init.sql', '2026-01-02T03:04:05.000000000Z')`); err != nil {
		t.Fatal(err)
	}
	created := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	if _, err := db.Exec(`INSERT INTO instances (id, name, engine, host, port, created_at)
		VALUES ('legacy', 'legacy', 'sqlserver', 'legacy.example', 1433, ?)`, created.Format("2006-01-02T15:04:05.000000000Z")); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	s, err := store.Open(path)
	if err != nil {
		t.Fatalf("open upgraded db: %v", err)
	}
	assertFactoryColumns(t, path)

	got, err := s.GetInstance(context.Background(), "legacy")
	if err != nil {
		t.Fatalf("get legacy instance: %v", err)
	}
	if got.ID != "legacy" || got.Name != "legacy" || got.Engine != "sqlserver" ||
		got.Host != "legacy.example" || got.Port != 1433 || !got.CreatedAt.Equal(created) {
		t.Fatalf("legacy row changed: %+v", got)
	}
	if got.Environment != "" || got.SQLUsername != "" || got.SQLPasswordEnc != nil ||
		got.Categories != "" || !got.UpdatedAt.IsZero() {
		t.Fatalf("legacy defaults wrong: %+v", got)
	}
	// The new columns are writable on the upgraded database.
	blob := []byte{0x00, 0xff, 0x10, 0x20}
	got.Environment = "prod"
	got.SQLUsername = "auditor"
	got.SQLPasswordEnc = blob
	got.Categories = "login,permission,ddl"
	got.UpdatedAt = created.Add(time.Hour)
	if err := s.SaveInstance(context.Background(), got); err != nil {
		t.Fatalf("save upgraded instance: %v", err)
	}
	after, err := s.GetInstance(context.Background(), "legacy")
	if err != nil {
		t.Fatal(err)
	}
	if after.Environment != "prod" || after.SQLUsername != "auditor" ||
		string(after.SQLPasswordEnc) != string(blob) || after.Categories != "login,permission,ddl" ||
		!after.UpdatedAt.Equal(created.Add(time.Hour)) || !after.CreatedAt.Equal(created) {
		t.Fatalf("upgraded row mismatch: %+v", after)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}

	// Reopening is idempotent and keeps the upgraded data.
	s2, err := store.Open(path)
	if err != nil {
		t.Fatalf("reopen upgraded db: %v", err)
	}
	defer s2.Close()
	again, err := s2.GetInstance(context.Background(), "legacy")
	if err != nil || again.Environment != "prod" || string(again.SQLPasswordEnc) != string(blob) {
		t.Fatalf("data lost after reopen: %+v, %v", again, err)
	}
	var count int
	raw, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer raw.Close()
	if err := raw.QueryRow(`SELECT COUNT(*) FROM schema_migrations WHERE version = 2`).Scan(&count); err != nil || count != 1 {
		t.Fatalf("migration 0002 records = %d, err %v", count, err)
	}
}

func TestMigration0002ReopenIdempotent(t *testing.T) {
	s, path := openTemp(t)
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	s2, err := store.Open(path)
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	defer s2.Close()
	if err := s2.SaveInstance(context.Background(), store.InstanceRecord{
		ID: "inst1", Name: "inst1", Engine: "sqlserver", Host: "h", Port: 1433,
	}); err != nil {
		t.Fatalf("save after reopen: %v", err)
	}
}

func TestSaveGetInstanceRoundTrip(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	created := time.Date(2026, 2, 3, 4, 5, 6, 789, time.UTC)
	updated := created.Add(90 * time.Second)
	blob := []byte{0x00, 0x01, 0xfe, 0xff, 's', 'e', 'c', 0x00}
	in := store.InstanceRecord{
		ID:             "inst-01",
		Name:           "Prod SQL 01",
		Engine:         "sqlserver",
		Host:           "db01.example",
		Port:           1433,
		Environment:    "prod",
		SQLUsername:    "sqlaudit_reader",
		SQLPasswordEnc: blob,
		Categories:     "login,permission,ddl",
		CreatedAt:      created,
		UpdatedAt:      updated,
	}
	if err := s.SaveInstance(ctx, in); err != nil {
		t.Fatalf("save: %v", err)
	}
	got, err := s.GetInstance(ctx, "inst-01")
	if err != nil {
		t.Fatalf("get: %v", err)
	}
	if got.ID != in.ID || got.Name != in.Name || got.Engine != in.Engine ||
		got.Host != in.Host || got.Port != in.Port || got.Environment != in.Environment ||
		got.SQLUsername != in.SQLUsername || string(got.SQLPasswordEnc) != string(blob) ||
		got.Categories != in.Categories || !got.CreatedAt.Equal(created) ||
		!got.UpdatedAt.Equal(updated) || got.CreatedAt.Location() != time.UTC {
		t.Fatalf("round trip mismatch:\n got %+v\nwant %+v", got, in)
	}

	// No password is stored as NULL, not an empty blob.
	noPw := in
	noPw.ID = "inst-02"
	noPw.SQLPasswordEnc = nil
	if err := s.SaveInstance(ctx, noPw); err != nil {
		t.Fatalf("save without password: %v", err)
	}
	got2, err := s.GetInstance(ctx, "inst-02")
	if err != nil {
		t.Fatal(err)
	}
	if got2.SQLPasswordEnc != nil {
		t.Fatalf("password blob = %v, want nil", got2.SQLPasswordEnc)
	}
}

func TestSaveInstanceUpsertPreservesCreatedAt(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	t0 := time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC)
	t1 := t0.Add(time.Minute)
	t2 := t0.Add(2 * time.Minute)
	if err := s.SaveInstance(ctx, store.InstanceRecord{
		ID: "inst1", Name: "old", Engine: "sqlserver", Host: "old.example", Port: 1433,
		Environment: "dev", SQLUsername: "old", SQLPasswordEnc: []byte("old-blob"),
		Categories: "login", CreatedAt: t0, UpdatedAt: t1,
	}); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveInstance(ctx, store.InstanceRecord{
		ID: "inst1", Name: "new", Engine: "sqlserver", Host: "new.example", Port: 1434,
		Environment: "prod", SQLUsername: "new", SQLPasswordEnc: []byte("new-blob"),
		Categories: "ddl,admin", CreatedAt: t2, UpdatedAt: t2,
	}); err != nil {
		t.Fatal(err)
	}
	got, err := s.GetInstance(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if got.Name != "new" || got.Host != "new.example" || got.Port != 1434 ||
		got.Environment != "prod" || got.SQLUsername != "new" ||
		string(got.SQLPasswordEnc) != "new-blob" || got.Categories != "ddl,admin" {
		t.Fatalf("upsert did not update fields: %+v", got)
	}
	if !got.CreatedAt.Equal(t0) || !got.UpdatedAt.Equal(t2) {
		t.Fatalf("timestamps: created %v (want %v), updated %v (want %v)",
			got.CreatedAt, t0, got.UpdatedAt, t2)
	}
}

func TestGetInstanceNotFound(t *testing.T) {
	s, _ := openTemp(t)
	_, err := s.GetInstance(context.Background(), "missing")
	if !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("want sql.ErrNoRows, got %v", err)
	}
}

func TestCreateInstanceInsertsAndRejectsDuplicate(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	first := store.InstanceRecord{ID: "inst-01", Name: "one", Engine: "sqlserver", Host: "first.example", Port: 1433, Categories: "login"}
	if err := s.CreateInstance(ctx, first); err != nil {
		t.Fatalf("create: %v", err)
	}
	dup := first
	dup.Host = "second.example"
	err := s.CreateInstance(ctx, dup)
	if !errors.Is(err, store.ErrInstanceExists) {
		t.Fatalf("duplicate error = %v, want ErrInstanceExists", err)
	}
	got, err := s.GetInstance(ctx, "inst-01")
	if err != nil {
		t.Fatal(err)
	}
	if got.Host != "first.example" {
		t.Fatalf("duplicate create changed stored row: %+v", got)
	}
	if err := s.CreateInstance(ctx, store.InstanceRecord{}); err == nil || errors.Is(err, store.ErrInstanceExists) {
		t.Fatalf("empty id error = %v, want a plain validation error", err)
	}
}

func TestMigration0003AppliesOnFreshDB(t *testing.T) {
	s, path := openTemp(t)
	cols := instanceColumns(t, path)
	for _, want := range []string{"audit_path", "sql_auth"} {
		if !cols[want] {
			t.Errorf("instances column %q missing; got %v", want, cols)
		}
	}
	ctx := context.Background()
	if err := s.SaveInstance(ctx, store.InstanceRecord{
		ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1433,
		AuditPath: "D:\\Audit", SQLAuth: "windows",
	}); err != nil {
		t.Fatal(err)
	}
	got, err := s.GetInstance(ctx, "a")
	if err != nil || got.AuditPath != "D:\\Audit" || got.SQLAuth != "windows" {
		t.Fatalf("round trip: %+v, %v", got, err)
	}
	if err := s.CreateInstance(ctx, store.InstanceRecord{ID: "b", Name: "b", Engine: "sqlserver", Host: "h", Port: 1433}); err != nil {
		t.Fatal(err)
	}
	got, err = s.GetInstance(ctx, "b")
	if err != nil || got.AuditPath != "" || got.SQLAuth != "sql" {
		t.Fatalf("defaults: %+v, %v", got, err)
	}
}

// TestMigration0003UpgradesExisting0002DB: a database at version 2 with a row
// gains both columns with their defaults and keeps its data.
func TestMigration0003UpgradesExisting0002DB(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v2.db")
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`CREATE TABLE schema_migrations (
		version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
		t.Fatal(err)
	}
	for i, name := range []string{"0001_init.sql", "0002_instances_factory.sql"} {
		body, err := os.ReadFile(filepath.Join("migrations", name))
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.Exec(string(body)); err != nil {
			t.Fatalf("apply %s: %v", name, err)
		}
		if _, err := db.Exec(`INSERT INTO schema_migrations (version, name, applied_at) VALUES (?, ?, '2026-01-02T03:04:05.000000000Z')`, i+1, name); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := db.Exec(`INSERT INTO instances (id, name, engine, host, port, created_at, updated_at)
		VALUES ('old', 'old', 'sqlserver', 'old.example', 1433, '2026-01-02T03:04:05.000000000Z', '2026-01-02T03:04:05.000000000Z')`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := store.Open(path)
	if err != nil {
		t.Fatalf("open upgraded db: %v", err)
	}
	defer s.Close()
	got, err := s.GetInstance(context.Background(), "old")
	if err != nil {
		t.Fatal(err)
	}
	if got.Host != "old.example" || got.AuditPath != "" || got.SQLAuth != "sql" {
		t.Fatalf("upgraded row: %+v", got)
	}
}
