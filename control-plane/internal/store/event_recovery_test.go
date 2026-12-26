package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"path/filepath"
	"testing"
	"time"
)

var recEventTime = time.Date(2026, 3, 4, 5, 6, 7, 0, time.UTC)

func recStr(v string) *string { return &v }

func recEvent(id string, seq uint64, principal, raw string) Event {
	return Event{
		ID: id, OccurredAt: recEventTime, ReceivedAt: recEventTime.Add(time.Minute),
		InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED",
		Principal: principal, ClientHost: recStr("10.0.0.1"), Success: false,
		Severity: "high", SessionID: "s1", SequenceNo: seq, Raw: raw,
	}
}

func recRaw(fileName string, offset, seq int64) string {
	return fmt.Sprintf(`{"file_name":%q,"audit_file_offset":%d,"sequence_number":%d}`, fileName, offset, seq)
}

func recOpen(t *testing.T) (*Store, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "recovery.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s, path
}

func recDB(t *testing.T, path string) *sql.DB {
	t.Helper()
	db, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(15000)")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = db.Close() })
	return db
}

func TestNormalInsertPopulatesSourceKeyAndRecovered(t *testing.T) {
	ctx := context.Background()
	s, path := recOpen(t)
	withPos := recEvent("n1", 1, "alice", recRaw("audit_01.sqlaudit", 123, 45))
	if err := s.Insert(ctx, withPos); err != nil {
		t.Fatal(err)
	}
	fallback := recEvent("n2", 2, "alice", "{}")
	if acc, dup, rej, err := s.InsertBatch(ctx, []Event{fallback}); err != nil || acc != 1 || dup != 0 || rej != 0 {
		t.Fatalf("normal batch = %d/%d/%d, %v; want 1/0/0 nil", acc, dup, rej, err)
	}
	db := recDB(t, path)
	var recovered int
	var key sql.NullString
	if err := db.QueryRow(`SELECT recovered, source_key FROM audit_events WHERE id = 'n1'`).Scan(&recovered, &key); err != nil {
		t.Fatal(err)
	}
	wantPos := "p:" + fmt.Sprintf("%x", []byte("audit_01.sqlaudit")) + ":123:45"
	if recovered != 0 || !key.Valid || key.String != wantPos {
		t.Fatalf("normal insert = recovered %d key %v, want 0 %q", recovered, key, wantPos)
	}
	if err := db.QueryRow(`SELECT recovered, source_key FROM audit_events WHERE id = 'n2'`).Scan(&recovered, &key); err != nil {
		t.Fatal(err)
	}
	if recovered != 0 || !key.Valid || len(key.String) < 3 || key.String[:2] != "c:" {
		t.Fatalf("fallback normal insert = recovered %d key %v, want 0 content key", recovered, key)
	}
}

func TestRecoveredInsertDeduplicatesByMultiset(t *testing.T) {
	ctx := context.Background()
	s, path := recOpen(t)
	pos1 := recRaw("audit_01.sqlaudit", 10, 1)
	pos2 := recRaw("audit_02.sqlaudit", 20, 2)
	for _, e := range []Event{
		recEvent("seed-c1", 1, "alice", "{}"),
		recEvent("seed-c2a", 2, "bob", "{}"),
		recEvent("seed-c2b", 3, "bob", "{}"),
		recEvent("seed-p1", 4, "carol", pos1),
	} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("seed %s: %v", e.ID, err)
		}
	}
	rec := func(e Event) Event { e.Recovered = true; return e }
	batch := []Event{
		rec(recEvent("rec-c1a", 10, "alice", "{}")),
		rec(recEvent("rec-c1b", 11, "alice", "{}")),
		rec(recEvent("rec-c2", 12, "bob", "{}")),
		rec(recEvent("rec-c3a", 13, "dave", "{}")),
		rec(recEvent("rec-c3b", 14, "dave", "{}")),
		rec(recEvent("rec-p1", 15, "carol", pos1)),
		rec(recEvent("rec-p2", 16, "erin", pos2)),
	}
	acc, dup, rej, err := s.InsertBatch(ctx, batch)
	if err != nil || acc != 4 || dup != 3 || rej != 0 {
		t.Fatalf("first recovery pass = %d/%d/%d, %v; want 4/3/0 nil", acc, dup, rej, err)
	}
	db := recDB(t, path)
	rows, err := db.Query(`SELECT id FROM audit_events WHERE recovered = 1 ORDER BY id`)
	if err != nil {
		t.Fatal(err)
	}
	var gotRecovered []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			t.Fatal(err)
		}
		gotRecovered = append(gotRecovered, id)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	_ = rows.Close()
	wantRecovered := []string{"rec-c1b", "rec-c3a", "rec-c3b", "rec-p2"}
	if fmt.Sprint(gotRecovered) != fmt.Sprint(wantRecovered) {
		t.Fatalf("recovered ids = %v, want %v", gotRecovered, wantRecovered)
	}
	var total, normal int
	if err := db.QueryRow(`SELECT COUNT(*) FROM audit_events`).Scan(&total); err != nil {
		t.Fatal(err)
	}
	if err := db.QueryRow(`SELECT COUNT(*) FROM audit_events WHERE recovered = 0`).Scan(&normal); err != nil {
		t.Fatal(err)
	}
	if total != 8 || normal != 4 {
		t.Fatalf("after first pass total=%d normal=%d, want 8/4", total, normal)
	}
	var seedKey, newKey string
	if err := db.QueryRow(`SELECT source_key FROM audit_events WHERE id = 'seed-c1'`).Scan(&seedKey); err != nil {
		t.Fatal(err)
	}
	if err := db.QueryRow(`SELECT source_key FROM audit_events WHERE id = 'rec-c1b'`).Scan(&newKey); err != nil {
		t.Fatal(err)
	}
	if seedKey != newKey {
		t.Fatalf("recovered key %q != existing key %q", newKey, seedKey)
	}

	pass2 := []Event{
		rec(recEvent("pass2-c1a", 110, "alice", "{}")),
		rec(recEvent("pass2-c1b", 111, "alice", "{}")),
		rec(recEvent("pass2-c2", 112, "bob", "{}")),
		rec(recEvent("pass2-c3a", 113, "dave", "{}")),
		rec(recEvent("pass2-c3b", 114, "dave", "{}")),
		rec(recEvent("pass2-p1", 115, "carol", pos1)),
		rec(recEvent("pass2-p2", 116, "erin", pos2)),
	}
	acc, dup, rej, err = s.InsertBatch(ctx, pass2)
	if err != nil || acc != 0 || dup != len(pass2) || rej != 0 {
		t.Fatalf("second recovery pass = %d/%d/%d, %v; want 0/%d/0 nil", acc, dup, rej, err, len(pass2))
	}
	if err := db.QueryRow(`SELECT COUNT(*) FROM audit_events`).Scan(&total); err != nil {
		t.Fatal(err)
	}
	if total != 8 {
		t.Fatalf("second pass row count = %d, want 8 unchanged", total)
	}
	rows, err = db.Query(`SELECT id FROM audit_events WHERE recovered = 1 ORDER BY id`)
	if err != nil {
		t.Fatal(err)
	}
	gotRecovered = nil
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			t.Fatal(err)
		}
		gotRecovered = append(gotRecovered, id)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	_ = rows.Close()
	if fmt.Sprint(gotRecovered) != fmt.Sprint(wantRecovered) {
		t.Fatalf("recovered ids after second pass = %v, want %v", gotRecovered, wantRecovered)
	}
}

func TestRecoveredMixedBatchCountsNormalInserts(t *testing.T) {
	ctx := context.Background()
	s, path := recOpen(t)
	pos1 := recRaw("mix.sqlaudit", 10, 1)
	pos2 := recRaw("mix.sqlaudit", 20, 2)
	normal := recEvent("mix-n", 1, "alice", pos1)
	recoveredDup := recEvent("mix-rdup", 2, "bob", pos1)
	recoveredDup.Recovered = true
	recoveredNew := recEvent("mix-rnew", 3, "carol", pos2)
	recoveredNew.Recovered = true
	acc, dup, rej, err := s.InsertBatch(ctx, []Event{normal, recoveredDup, recoveredNew})
	if err != nil || acc != 2 || dup != 1 || rej != 0 {
		t.Fatalf("mixed batch = %d/%d/%d, %v; want 2/1/0 nil", acc, dup, rej, err)
	}
	db := recDB(t, path)
	rows, err := db.Query(`SELECT id, recovered FROM audit_events ORDER BY id`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	got := map[string]int{}
	for rows.Next() {
		var id string
		var recovered int
		if err := rows.Scan(&id, &recovered); err != nil {
			t.Fatal(err)
		}
		got[id] = recovered
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 || got["mix-n"] != 0 || got["mix-rnew"] != 1 {
		t.Fatalf("mixed batch stored = %v, want mix-n recovered 0 and mix-rnew recovered 1", got)
	}
	if _, ok := got["mix-rdup"]; ok {
		t.Fatal("recovered duplicate of same-batch normal insert was stored")
	}
}

func TestRecoveredSingleInsert(t *testing.T) {
	ctx := context.Background()
	s, path := recOpen(t)
	if err := s.Insert(ctx, recEvent("seed", 1, "alice", "{}")); err != nil {
		t.Fatal(err)
	}
	dup := recEvent("rdup", 2, "alice", "{}")
	dup.Recovered = true
	if err := s.Insert(ctx, dup); !errors.Is(err, ErrDuplicateEvent) {
		t.Fatalf("recovered duplicate insert err = %v, want ErrDuplicateEvent", err)
	}
	fresh := recEvent("rnew", 3, "bob", "{}")
	fresh.Recovered = true
	if err := s.Insert(ctx, fresh); err != nil {
		t.Fatalf("recovered new insert: %v", err)
	}
	db := recDB(t, path)
	var n int
	if err := db.QueryRow(`SELECT COUNT(*) FROM audit_events WHERE id = 'rdup'`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("recovered duplicate stored count = %d, err %v; want 0", n, err)
	}
	var recovered int
	if err := db.QueryRow(`SELECT recovered FROM audit_events WHERE id = 'rnew'`).Scan(&recovered); err != nil || recovered != 1 {
		t.Fatalf("recovered new row = %d, err %v; want recovered=1", recovered, err)
	}
}

func TestRecoveryMatchesLegacyBackfilledRows(t *testing.T) {
	ctx := context.Background()
	db, path := openMigrationDBAt(t, "0045_audit_health_notice.sql")
	legacyPos := recEvent("legacy-pos", 1, "alice", recRaw("legacy.sqlaudit", 500, 9))
	legacyFallback := recEvent("legacy-fallback", 2, "bob", "{}")
	insertLegacyEvent(t, db, legacyPos)
	insertLegacyEvent(t, db, legacyFallback)
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	samePos := recEvent("rec-pos", 10, "different", recRaw("legacy.sqlaudit", 500, 9))
	samePos.Recovered = true
	sameFallback := recEvent("rec-fallback", 11, "bob", "{}")
	sameFallback.Recovered = true
	newContent := recEvent("rec-new", 12, "carol", "{}")
	newContent.Recovered = true
	acc, dup, rej, err := s.InsertBatch(ctx, []Event{samePos, sameFallback, newContent})
	if err != nil || acc != 1 || dup != 2 || rej != 0 {
		t.Fatalf("recovery against legacy = %d/%d/%d, %v; want 1/2/0 nil", acc, dup, rej, err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT id, recovered FROM audit_events ORDER BY id`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	got := map[string]int{}
	for rows.Next() {
		var id string
		var recovered int
		if err := rows.Scan(&id, &recovered); err != nil {
			t.Fatal(err)
		}
		got[id] = recovered
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if len(got) != 3 || got["legacy-pos"] != 0 || got["legacy-fallback"] != 0 || got["rec-new"] != 1 {
		t.Fatalf("legacy recovery stored = %v, want legacy rows at 0 and rec-new at 1", got)
	}
}
