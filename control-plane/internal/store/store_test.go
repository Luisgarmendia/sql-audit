package store_test

import (
	"context"
	"database/sql"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
	_ "modernc.org/sqlite"
)

func tables(t *testing.T, path string) []string {
	t.Helper()
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Query(`SELECT name FROM sqlite_master WHERE type = 'table'`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var n string
		if err := rows.Scan(&n); err != nil {
			t.Fatal(err)
		}
		out = append(out, n)
	}
	return out
}

func openTemp(t *testing.T) (*store.Store, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "audit.db")
	s, err := store.Open(path)
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s, path
}

func strPtr(s string) *string { return &s }

func rawJournalMode(t *testing.T, path string) string {
	t.Helper()
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	var mode string
	if err := db.QueryRow(`PRAGMA journal_mode`).Scan(&mode); err != nil {
		t.Fatal(err)
	}
	return mode
}

func explainQueryPlan(t *testing.T, path, query string, args ...any) string {
	t.Helper()
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Query("EXPLAIN QUERY PLAN "+query, args...)
	if err != nil {
		t.Fatalf("explain %q: %v", query, err)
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
	return strings.Join(details, " | ")
}

func event(id, instance string, db *string, seq uint64) store.Event {
	return store.Event{
		ID:           id,
		OccurredAt:   time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC).Add(time.Duration(seq) * time.Second),
		ReceivedAt:   time.Date(2026, 1, 2, 3, 5, 0, 0, time.UTC),
		InstanceID:   instance,
		DatabaseName: db,
		Engine:       "sql_server",
		Category:     "login",
		Action:       "LOGIN_FAILED",
		Principal:    "sa",
		ClientHost:   strPtr("10.0.0.1"),
		Success:      false,
		Severity:     "high",
		SessionID:    "s1",
		SequenceNo:   seq,
		Raw:          `{"k":"v"}`,
	}
}

func TestOpenAppliesMigrationsAndIsIdempotent(t *testing.T) {
	s, path := openTemp(t)
	want := []string{"agents", "alarm_incidents", "alarm_rules", "audit_events", "instances"}
	got := tables(t, path)
	for _, w := range want {
		found := false
		for _, g := range got {
			found = found || g == w
		}
		if !found {
			t.Errorf("table %q missing; got %v", w, got)
		}
	}
	if err := s.Insert(context.Background(), event("e1", "i1", nil, 1)); err != nil {
		t.Fatalf("insert: %v", err)
	}
	if err := s.Close(); err != nil {
		t.Fatalf("close: %v", err)
	}

	s2, err := store.Open(path)
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	defer s2.Close()
	evs, err := s2.QueryByInstance(context.Background(), "i1", 10)
	if err != nil || len(evs) != 1 {
		t.Fatalf("data lost after reopen: %v %v", evs, err)
	}
}

func TestOpenEnablesWALMode(t *testing.T) {
	s, path := openTemp(t)
	ctx := context.Background()
	if err := s.Insert(ctx, event("e1", "i1", nil, 1)); err != nil {
		t.Fatalf("insert: %v", err)
	}
	if mode := rawJournalMode(t, path); !strings.EqualFold(mode, "wal") {
		t.Fatalf("journal_mode = %q, want wal", mode)
	}
	if err := s.Close(); err != nil {
		t.Fatalf("close: %v", err)
	}
	if info, err := os.Stat(path + "-wal"); err == nil && info.Size() != 0 {
		t.Fatalf("-wal not truncated on close: %d bytes", info.Size())
	} else if err != nil && !os.IsNotExist(err) {
		t.Fatalf("stat -wal: %v", err)
	}
	s2, err := store.Open(path)
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	defer s2.Close()
	if mode := rawJournalMode(t, path); !strings.EqualFold(mode, "wal") {
		t.Fatalf("reopened journal_mode = %q, want wal", mode)
	}
	evs, err := s2.QueryByInstance(ctx, "i1", 10)
	if err != nil || len(evs) != 1 {
		t.Fatalf("data lost after reopen: %v %v", evs, err)
	}
}

func TestInsertQueryRoundTrip(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	in := event("e1", "i1", strPtr("db1"), 1)
	if err := s.Insert(ctx, in); err != nil {
		t.Fatalf("insert: %v", err)
	}
	out, err := s.QueryByInstance(ctx, "i1", 10)
	if err != nil || len(out) != 1 {
		t.Fatalf("query: %v %v", out, err)
	}
	g := out[0]
	if g.ID != in.ID || !g.OccurredAt.Equal(in.OccurredAt) || !g.ReceivedAt.Equal(in.ReceivedAt) ||
		g.OccurredAt.Location() != time.UTC ||
		g.InstanceID != "i1" || g.DatabaseName == nil || *g.DatabaseName != "db1" ||
		g.Engine != in.Engine || g.Category != "login" || g.Action != "LOGIN_FAILED" ||
		g.Principal != "sa" || g.ClientHost == nil || *g.ClientHost != "10.0.0.1" ||
		g.ObjectName != nil || g.Success || g.Severity != "high" || g.SessionID != "s1" ||
		g.SequenceNo != 1 || g.Raw != in.Raw {
		t.Errorf("round trip mismatch:\n got %+v\nwant %+v", g, in)
	}
}

func TestInsertQueryRoundTripApplicationName(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	in := event("e1", "i1", nil, 1)
	in.ApplicationName = strPtr("SSMS")
	none := event("e2", "i1", nil, 2)
	if err := s.Insert(ctx, in); err != nil {
		t.Fatal(err)
	}
	if err := s.Insert(ctx, none); err != nil {
		t.Fatal(err)
	}
	out, err := s.QueryByInstance(ctx, "i1", 10)
	if err != nil || len(out) != 2 {
		t.Fatalf("query: %v %v", out, err)
	}
	if out[0].ID != "e2" || out[0].ApplicationName != nil || out[1].ApplicationName == nil || *out[1].ApplicationName != "SSMS" {
		t.Errorf("application_name mismatch: %+v", out)
	}
}

func TestQueryFilters(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	for _, e := range []store.Event{
		event("a", "i1", strPtr("db1"), 1),
		event("b", "i1", strPtr("db2"), 2),
		event("c", "i1", nil, 3),
		event("d", "i2", strPtr("db1"), 1),
	} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	ids := func(evs []store.Event) []string {
		var r []string
		for _, e := range evs {
			r = append(r, e.ID)
		}
		return r
	}
	tests := []struct {
		name string
		run  func() ([]store.Event, error)
		want []string
	}{
		{"instance newest first", func() ([]store.Event, error) { return s.QueryByInstance(ctx, "i1", 10) }, []string{"c", "b", "a"}},
		{"instance limit", func() ([]store.Event, error) { return s.QueryByInstance(ctx, "i1", 2) }, []string{"c", "b"}},
		{"instance+database", func() ([]store.Event, error) { return s.QueryByInstanceDatabase(ctx, "i1", "db1", 10) }, []string{"a"}},
		{"other instance same db", func() ([]store.Event, error) { return s.QueryByInstanceDatabase(ctx, "i2", "db1", 10) }, []string{"d"}},
		{"unknown instance", func() ([]store.Event, error) { return s.QueryByInstance(ctx, "nope", 10) }, nil},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			evs, err := tc.run()
			if err != nil {
				t.Fatal(err)
			}
			got := ids(evs)
			if len(got) != len(tc.want) {
				t.Fatalf("got %v want %v", got, tc.want)
			}
			for i := range got {
				if got[i] != tc.want[i] {
					t.Fatalf("got %v want %v", got, tc.want)
				}
			}
		})
	}
}

func TestInsertRejectsDuplicateAndLeavesDataUnchanged(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	if err := s.Insert(ctx, event("a", "i1", nil, 1)); err != nil {
		t.Fatal(err)
	}
	err := s.Insert(ctx, event("b", "i1", nil, 1)) // same instance+sequence_no
	if !errors.Is(err, store.ErrDuplicateEvent) {
		t.Fatalf("want ErrDuplicateEvent, got %v", err)
	}
	evs, _ := s.QueryByInstance(ctx, "i1", 10)
	if len(evs) != 1 || evs[0].ID != "a" {
		t.Fatalf("data changed: %+v", evs)
	}
}

func TestInsertBatchCountsNewDuplicatesAndRejected(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	if err := s.Insert(ctx, event("existing", "i1", nil, 1)); err != nil {
		t.Fatal(err)
	}
	toolarge := event("toolarge", "i1", nil, 9)
	toolarge.SequenceNo = uint64(1) << 63
	accepted, duplicates, rejected, err := s.InsertBatch(ctx, []store.Event{
		event("new1", "i1", nil, 2),
		event("existing", "i1", nil, 99),
		event("dupseq", "i1", nil, 1),
		event("new2", "i2", nil, 1),
		event("new2", "i2", nil, 1),
		toolarge,
		event("new3", "i1", nil, 3),
	})
	if err != nil {
		t.Fatalf("insert batch: %v", err)
	}
	if accepted != 3 || duplicates != 3 || rejected != 1 {
		t.Fatalf("accepted=%d duplicates=%d rejected=%d, want 3/3/1", accepted, duplicates, rejected)
	}
	got, total, err := s.QueryEvents(ctx, store.EventFilter{Limit: store.MaxEventLimit})
	if err != nil {
		t.Fatal(err)
	}
	if total != 4 {
		t.Fatalf("total = %d, want 4", total)
	}
	var ids []string
	for _, e := range got {
		ids = append(ids, e.ID)
	}
	slices.Sort(ids)
	if !slices.Equal(ids, []string{"existing", "new1", "new2", "new3"}) {
		t.Fatalf("stored ids = %v", ids)
	}
	if _, err := s.EventByID(ctx, "toolarge"); !errors.Is(err, store.ErrEventNotFound) {
		t.Fatalf("rejected event lookup = %v, want ErrEventNotFound", err)
	}
}

func TestInsertBatchEmptyIsNoOp(t *testing.T) {
	s, _ := openTemp(t)
	accepted, duplicates, rejected, err := s.InsertBatch(context.Background(), nil)
	if err != nil || accepted != 0 || duplicates != 0 || rejected != 0 {
		t.Fatalf("empty batch = %d/%d/%d err %v, want 0/0/0 nil", accepted, duplicates, rejected, err)
	}
}

func TestInsertBatchRollsBackWholeBatchOnFailure(t *testing.T) {
	s, path := openTemp(t)
	ctx := context.Background()
	db, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(15000)")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(`CREATE TRIGGER fail_boom BEFORE INSERT ON audit_events
		WHEN NEW.id = 'boom' BEGIN SELECT RAISE(ABORT, 'boom'); END`); err != nil {
		t.Fatalf("create trigger: %v", err)
	}
	_, _, _, err = s.InsertBatch(ctx, []store.Event{
		event("ok1", "i1", nil, 1),
		event("boom", "i1", nil, 2),
		event("ok2", "i1", nil, 3),
	})
	if err == nil {
		t.Fatal("want error from failing row")
	}
	evs, err := s.QueryByInstance(ctx, "i1", 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(evs) != 0 {
		t.Fatalf("partial batch persisted: %+v", evs)
	}
}

func TestQueryRejectsNonPositiveLimit(t *testing.T) {
	s, _ := openTemp(t)
	if _, err := s.QueryByInstance(context.Background(), "i1", 0); err == nil {
		t.Fatal("want error for limit 0")
	}
}

func TestInsertQueryRoundTripStatement(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	in := event("e1", "i1", nil, 1)
	in.Statement = strPtr("DROP TABLE dbo.Clientes")
	none := event("e2", "i1", nil, 2)
	for _, e := range []store.Event{in, none} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	out, err := s.QueryByInstance(ctx, "i1", 10)
	if err != nil || len(out) != 2 {
		t.Fatalf("query: %v %v", out, err)
	}
	if out[0].ID != "e2" || out[0].Statement != nil {
		t.Errorf("absent statement = %+v", out[0].Statement)
	}
	if out[1].Statement == nil || *out[1].Statement != "DROP TABLE dbo.Clientes" {
		t.Errorf("statement = %v", out[1].Statement)
	}
	byID, err := s.EventByID(ctx, "e1")
	if err != nil || byID.Statement == nil || *byID.Statement != "DROP TABLE dbo.Clientes" {
		t.Errorf("EventByID statement = %v, %v", byID.Statement, err)
	}
	if byID, err := s.EventByID(ctx, "e2"); err != nil || byID.Statement != nil {
		t.Errorf("EventByID absent statement = %v, %v", byID.Statement, err)
	}
}
