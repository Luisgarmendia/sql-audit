package store

import (
	"context"
	"database/sql"
	"fmt"
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

func ftsEvent(id string, seq uint64, principal, action, object string) Event {
	at := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC).Add(time.Duration(seq) * time.Second)
	obj := object
	return Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver",
		Category: "dml", Action: action, Principal: principal, ObjectName: &obj,
		Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
	}
}

func ftsRowCount(t *testing.T, s *Store, match string) int {
	t.Helper()
	var n int
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM audit_events_fts WHERE audit_events_fts MATCH ?`, match).Scan(&n); err != nil {
		t.Fatalf("fts count %q: %v", match, err)
	}
	return n
}

func buildAll(t *testing.T, s *Store, batch int) int {
	t.Helper()
	calls := 0
	for {
		calls++
		done, err := s.BuildSearchIndexBatch(context.Background(), batch)
		if err != nil {
			t.Fatalf("build batch: %v", err)
		}
		if done {
			return calls
		}
		if calls > 1000 {
			t.Fatal("builder did not finish")
		}
	}
}

func TestProbeFTS5(t *testing.T) {
	if err := ProbeFTS5(); err != nil {
		t.Fatalf("modernc sqlite build must support FTS5: %v", err)
	}
}

func TestFTSMigrationFreshIsReady(t *testing.T) {
	s, _ := openStorageTemp(t)
	st, err := s.SearchIndexStatus(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if st.State != SearchIndexReady || st.Percent != 100 {
		t.Fatalf("fresh status = %+v, want ready 100%%", st)
	}
	if !s.SearchIndexAvailable() {
		t.Fatal("search index must be available")
	}
}

func TestFTSMigrationOn0021DatabaseDoesNotIndexInMigration(t *testing.T) {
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
	for _, m := range ms {
		if m.name > "0021_agent_spec_state.sql" {
			break
		}
		if err := applyMigration(ctx, db, m); err != nil {
			t.Fatal(err)
		}
	}
	for i := 1; i <= 5; i++ {
		if _, err := db.ExecContext(ctx, insertEventSQL,
			fmt.Sprintf("old%d", i), "2026-01-01T00:00:00.000000000Z", "2026-01-01T00:00:00.000000000Z", "i1", nil, "sqlserver",
			"dml", "SELECT", "legacyuser", nil, "dbo.t", 1, "info", "s", i, "{}", nil, nil); err != nil {
			t.Fatal(err)
		}
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	s, err := Open(path)
	if err != nil {
		t.Fatalf("open 0021 database: %v", err)
	}
	defer func() { _ = s.Close() }()
	var name string
	if err := s.db.QueryRow(`SELECT name FROM schema_migrations WHERE version = 22`).Scan(&name); err != nil || name != "0022_events_fts.sql" {
		t.Fatalf("migration 22 = %q, %v", name, err)
	}
	st, err := s.SearchIndexStatus(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if st.State != SearchIndexBuilding || st.Percent != 0 || st.Target != 5 {
		t.Fatalf("status after migration = %+v, want building 0%% target 5", st)
	}
	if got := ftsRowCount(t, s, "legacyuser"); got != 0 {
		t.Fatalf("migration indexed %d existing rows; the builder must do it", got)
	}
	// Event inserted before the build is covered by the trigger immediately.
	if err := s.Insert(ctx, ftsEvent("new1", 100, "freshuser", "SELECT", "dbo.t")); err != nil {
		t.Fatal(err)
	}
	if got := ftsRowCount(t, s, "freshuser"); got != 1 {
		t.Fatalf("new row indexed by trigger = %d, want 1", got)
	}
	buildAll(t, s, 2)
	if got := ftsRowCount(t, s, "legacyuser"); got != 5 {
		t.Fatalf("legacy rows indexed = %d, want 5", got)
	}
	if got := ftsRowCount(t, s, "freshuser"); got != 1 {
		t.Fatalf("new row double-indexed or lost: %d", got)
	}
	if st, _ := s.SearchIndexStatus(ctx); st.State != SearchIndexReady || st.Percent != 100 {
		t.Fatalf("final status = %+v", st)
	}
	if _, err := s.db.Exec(`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('integrity-check')`); err != nil {
		t.Fatalf("fts integrity-check: %v", err)
	}
}

func TestFTSTriggersKeepIndexInSyncOnInsertAndRetentionDelete(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	for i := 1; i <= 4; i++ {
		if err := s.Insert(ctx, ftsEvent(fmt.Sprintf("e%d", i), uint64(i), "carol", "SELECT", "dbo.orders")); err != nil {
			t.Fatal(err)
		}
	}
	if got := ftsRowCount(t, s, "carol"); got != 4 {
		t.Fatalf("after insert = %d, want 4", got)
	}
	cutoff := time.Date(2026, 3, 1, 10, 0, 3, 0, time.UTC) // deletes seq 1 and 2
	n, err := s.DeleteEventsBefore(ctx, cutoff, 1)
	if err != nil || n != 2 {
		t.Fatalf("delete = %d, %v", n, err)
	}
	if got := ftsRowCount(t, s, "carol"); got != 2 {
		t.Fatalf("after retention delete = %d, want 2", got)
	}
	if _, err := s.db.Exec(`UPDATE audit_events SET principal = 'dave' WHERE id = 'e3'`); err != nil {
		t.Fatal(err)
	}
	if ftsRowCount(t, s, "carol") != 1 || ftsRowCount(t, s, "dave") != 1 {
		t.Fatal("update not reflected in index")
	}
	if _, err := s.db.Exec(`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('integrity-check')`); err != nil {
		t.Fatalf("fts integrity-check: %v", err)
	}
}

func TestFTSDeleteOfUnindexedRangeKeepsIndexConsistent(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "x.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	// Simulate a pre-existing backlog: rows exist, build target covers them, nothing built yet.
	for i := 1; i <= 4; i++ {
		if err := s.Insert(ctx, ftsEvent(fmt.Sprintf("e%d", i), uint64(i), "erin", "SELECT", "dbo.t")); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.db.Exec(`DELETE FROM audit_events_fts`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.db.Exec(`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('delete-all')`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.db.Exec(`UPDATE settings SET value = '4' WHERE key = 'search.fts_build_target'`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.db.Exec(`UPDATE settings SET value = '0' WHERE key = 'search.fts_built_upto'`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.db.Exec(`UPDATE settings SET value = 'building' WHERE key = 'search.fts_state'`); err != nil {
		t.Fatal(err)
	}
	if _, err := s.DeleteEventsBefore(ctx, time.Date(2026, 3, 1, 10, 0, 3, 0, time.UTC), 10); err != nil {
		t.Fatal(err)
	}
	buildAll(t, s, 10)
	if got := ftsRowCount(t, s, "erin"); got != 2 {
		t.Fatalf("indexed = %d, want 2", got)
	}
	if _, err := s.db.Exec(`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('integrity-check')`); err != nil {
		t.Fatalf("fts integrity-check: %v", err)
	}
}

func TestSearchIndexBuilderBatchesProgressAndResume(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "b.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	for i := 1; i <= 10; i++ {
		if err := s.Insert(ctx, ftsEvent(fmt.Sprintf("e%d", i), uint64(i), "frank", "SELECT", "dbo.t")); err != nil {
			t.Fatal(err)
		}
	}
	// Turn the rows into a backlog: target 10, nothing indexed.
	for _, q := range []string{
		`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('delete-all')`,
		`UPDATE settings SET value = '10' WHERE key = 'search.fts_build_target'`,
		`UPDATE settings SET value = '0' WHERE key = 'search.fts_built_upto'`,
		`UPDATE settings SET value = 'building' WHERE key = 'search.fts_state'`,
	} {
		if _, err := s.db.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	done, err := s.BuildSearchIndexBatch(ctx, 4)
	if err != nil || done {
		t.Fatalf("first batch = %v, %v", done, err)
	}
	st, _ := s.SearchIndexStatus(ctx)
	if st.State != SearchIndexBuilding || st.BuiltUpto != 4 || st.Percent != 40 {
		t.Fatalf("after batch 1 = %+v", st)
	}
	if got := ftsRowCount(t, s, "frank"); got != 4 {
		t.Fatalf("indexed after batch 1 = %d, want 4", got)
	}
	// Restart: reopen and continue from stored progress.
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	s, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	if st, _ := s.SearchIndexStatus(ctx); st.BuiltUpto != 4 || st.State != SearchIndexBuilding {
		t.Fatalf("progress lost across restart: %+v", st)
	}
	calls := buildAll(t, s, 4)
	if calls < 2 {
		t.Fatalf("builder finished in %d calls, want bounded batches", calls)
	}
	if got := ftsRowCount(t, s, "frank"); got != 10 {
		t.Fatalf("indexed = %d, want 10", got)
	}
	if st, _ := s.SearchIndexStatus(ctx); st.State != SearchIndexReady || st.Percent != 100 {
		t.Fatalf("final = %+v", st)
	}
}

func TestMarkSearchIndexUnavailable(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	if err := s.MarkSearchIndexUnavailable(ctx); err != nil {
		t.Fatal(err)
	}
	if st, _ := s.SearchIndexStatus(ctx); st.State != SearchIndexUnavailable {
		t.Fatalf("state = %q", st.State)
	}
	if got := s.searchMatch(ctx, "alice"); got != "" {
		t.Fatalf("unavailable index must fall back, got match %q", got)
	}
}

func TestBuildFTSMatch(t *testing.T) {
	cols := ftsSearchColumns
	tests := []struct {
		name, in, want string
	}{
		{"single word prefix", "alice", cols + `("alice"*)`},
		{"two words anded", "alice select", cols + `("alice"* AND "select"*)`},
		{"uppercase operators are plain words", "a AND b OR c NOT d NEAR e", cols + `("a"* AND "and"* AND "b"* AND "or"* AND "c"* AND "not"* AND "d"* AND "near"* AND "e"*)`},
		{"quotes dropped", `"foo" "bar`, cols + `("foo"* AND "bar"*)`},
		{"star caret colon dropped", `foo* ^bar col:umn`, cols + `("foo"* AND "bar"* AND "col"* AND "umn"*)`},
		{"column filter attempt", `statement : drop`, cols + `("statement"* AND "drop"*)`},
		{"parens and dash", `(a) -b`, cols + `("a"* AND "b"*)`},
		{"domain user splits", `CORP\alice`, cols + `("corp"* AND "alice"*)`},
		{"unicode kept", `Müller Ñandú`, cols + `("müller"* AND "ñandú"*)`},
		{"digits", `10.0.0.5`, cols + `("10"* AND "0"* AND "0"* AND "5"*)`},
		{"only punctuation", `--- ***`, ""},
		{"empty", `   `, ""},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := buildFTSMatch(tt.in); got != tt.want {
				t.Fatalf("buildFTSMatch(%q) = %q, want %q", tt.in, got, tt.want)
			}
		})
	}
	t.Run("term count is bounded", func(t *testing.T) {
		in := ""
		for i := 0; i < 100; i++ {
			in += fmt.Sprintf("w%d ", i)
		}
		got := buildFTSMatch(in)
		if n := countOccurrences(got, " AND ") + 1; n != maxFTSTerms {
			t.Fatalf("terms = %d, want %d", n, maxFTSTerms)
		}
	})
}

func countOccurrences(s, sub string) int {
	n := 0
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			n++
		}
	}
	return n
}

func TestFTSMatchIsExecutableForHostileInput(t *testing.T) {
	s, _ := openStorageTemp(t)
	for _, in := range []string{`"`, `a" OR "b`, `* AND`, `NEAR(a b)`, `{principal}: x`, `^`, `a:`, `')--`, "x\x00y", `ñ`} {
		m := buildFTSMatch(in)
		if m == "" {
			continue
		}
		if got := ftsRowCount(t, s, m); got != 0 {
			t.Fatalf("match %q (from %q) hit %d rows in an empty index", m, in, got)
		}
	}
}

func TestQueryEventsFTSMatchesLikeForWholeWords(t *testing.T) {
	ctx := context.Background()
	seed := func(s *Store) {
		rows := []struct{ id, principal, action, object string }{
			{"a", "alice", "SELECT", "dbo.Orders"},
			{"b", "bob", "UPDATE", "dbo.Customers"},
			{"c", "ALICE", "DELETE", "sales.orders"},
			{"d", "carol", "INSERT", "dbo.Invoices"},
			{"e", "alicia", "SELECT", "hr.Staff"},
		}
		for i, r := range rows {
			if err := s.Insert(ctx, ftsEvent(r.id, uint64(i+1), r.principal, r.action, r.object)); err != nil {
				t.Fatal(err)
			}
		}
	}
	like, _ := openStorageTemp(t)
	seed(like)
	if err := like.MarkSearchIndexUnavailable(ctx); err != nil {
		t.Fatal(err)
	}
	fts, _ := openStorageTemp(t)
	seed(fts)
	if st, _ := fts.SearchIndexStatus(ctx); st.State != SearchIndexReady {
		t.Fatalf("seeded fresh store must be ready: %+v", st)
	}
	ids := func(evs []Event) []string {
		out := []string{}
		for _, e := range evs {
			out = append(out, e.ID)
		}
		return out
	}
	for _, q := range []string{"alice", "ALICE", "orders", "dbo", "select", "Customers", "sales", "carol", "nomatch", "hr", "Staff"} {
		t.Run(q, func(t *testing.T) {
			want, wantTotal, err := like.QueryEvents(ctx, EventFilter{Query: q})
			if err != nil {
				t.Fatal(err)
			}
			got, gotTotal, err := fts.QueryEvents(ctx, EventFilter{Query: q})
			if err != nil {
				t.Fatal(err)
			}
			if !reflect.DeepEqual(ids(got), ids(want)) || gotTotal != wantTotal {
				t.Fatalf("q=%q fts=%v/%d like=%v/%d", q, ids(got), gotTotal, ids(want), wantTotal)
			}
		})
	}
	t.Run("prefix term and other filters combine", func(t *testing.T) {
		got, total, err := fts.QueryEvents(ctx, EventFilter{Query: "ali", Action: "SELECT"})
		if err != nil {
			t.Fatal(err)
		}
		if total != 2 || !reflect.DeepEqual(ids(got), []string{"e", "a"}) {
			t.Fatalf("ali+SELECT = %v/%d", ids(got), total)
		}
	})
	t.Run("statement is indexed but not searched by q", func(t *testing.T) {
		stmt := "DROP TABLE secretword"
		ev := ftsEvent("s1", 50, "zed", "SELECT", "dbo.t")
		ev.Statement = &stmt
		if err := fts.Insert(ctx, ev); err != nil {
			t.Fatal(err)
		}
		_, total, err := fts.QueryEvents(ctx, EventFilter{Query: "secretword"})
		if err != nil || total != 0 {
			t.Fatalf("q must not search statement: total=%d err=%v", total, err)
		}
		if got := ftsRowCount(t, fts, "secretword"); got != 1 {
			t.Fatalf("statement not indexed: %d", got)
		}
	})
	t.Run("hostile input is not FTS syntax", func(t *testing.T) {
		for _, q := range []string{`"`, `alice OR bob`, `principal:alice`, `ali*`, `NEAR(alice bob)`, `NEAR alice`} {
			if _, _, err := fts.QueryEvents(ctx, EventFilter{Query: q}); err != nil {
				t.Fatalf("q=%q: %v", q, err)
			}
		}
		_, total, _ := fts.QueryEvents(ctx, EventFilter{Query: "alice OR bob"})
		if total != 0 {
			t.Fatalf("'alice OR bob' must AND the words, got total %d", total)
		}
	})
	t.Run("queries with punctuation keep substring semantics", func(t *testing.T) {
		// All 5 seeded objects and the statement-test event s1 contain a dot.
		for q, want := range map[string]int{".": 6, "o.ord": 1, "dbo.": 4, "alice*": 0} {
			got, gt, err := fts.QueryEvents(ctx, EventFilter{Query: q})
			if err != nil || gt != want || len(got) != want {
				t.Fatalf("q=%q got %d/%d want %d err %v", q, len(got), gt, want, err)
			}
		}
	})
	t.Run("building state uses LIKE substring semantics", func(t *testing.T) {
		b, _ := openStorageTemp(t)
		seed(b)
		if _, err := b.db.Exec(`UPDATE settings SET value = 'building' WHERE key = 'search.fts_state'`); err != nil {
			t.Fatal(err)
		}
		_, total, err := b.QueryEvents(ctx, EventFilter{Query: "lic"})
		if err != nil || total != 3 {
			t.Fatalf("substring 'lic' while building: total=%d err=%v, want 3", total, err)
		}
		_, total, _ = fts.QueryEvents(ctx, EventFilter{Query: "lic"})
		if total != 0 {
			t.Fatalf("token search must not match mid-word 'lic': %d", total)
		}
	})
}

func seedFTSPrincipals(t *testing.T, s *Store, names ...string) {
	t.Helper()
	for i, n := range names {
		if err := s.Insert(context.Background(), ftsEvent(fmt.Sprintf("p%d", i), uint64(i+1), n, "SELECT", "dbo.t")); err != nil {
			t.Fatal(err)
		}
	}
}

func TestResetSearchIndexRebuildsFromScratch(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	seedFTSPrincipals(t, s, "ann", "ben", "cat")
	if err := s.ResetSearchIndex(ctx); err != nil {
		t.Fatal(err)
	}
	st, _ := s.SearchIndexStatus(ctx)
	if st.State != SearchIndexBuilding || st.BuiltUpto != 0 || st.Target != 3 {
		t.Fatalf("after reset = %+v, want building 0/3", st)
	}
	if got := ftsRowCount(t, s, "ann OR ben OR cat"); got != 0 {
		t.Fatalf("index not cleared: %d", got)
	}
	buildAll(t, s, 2)
	if got := ftsRowCount(t, s, "ann OR ben OR cat"); got != 3 {
		t.Fatalf("rebuilt = %d, want 3", got)
	}
	if _, err := s.db.Exec(`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('integrity-check')`); err != nil {
		t.Fatalf("integrity-check: %v", err)
	}
	// Empty database goes straight back to ready.
	e, _ := openStorageTemp(t)
	if err := e.ResetSearchIndex(ctx); err != nil {
		t.Fatal(err)
	}
	if st, _ := e.SearchIndexStatus(ctx); st.State != SearchIndexReady {
		t.Fatalf("empty reset = %+v", st)
	}
}

func TestCheckSearchIndexDetectsInconsistency(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	seedFTSPrincipals(t, s, "ann", "ben", "cat", "dan")
	if ok, err := s.CheckSearchIndex(ctx); err != nil || !ok {
		t.Fatalf("consistent index = %v, %v", ok, err)
	}
	t.Run("renumbered rowids", func(t *testing.T) {
		// What a rowid renumbering looks like: same row count, content at other ids.
		if _, err := s.db.Exec(`UPDATE audit_events SET rowid = rowid + 100`); err != nil {
			t.Fatal(err)
		}
		if ok, err := s.CheckSearchIndex(ctx); err != nil || ok {
			t.Fatalf("renumbered index = %v, %v; want inconsistent", ok, err)
		}
	})
	t.Run("missing entries", func(t *testing.T) {
		s2, _ := openStorageTemp(t)
		seedFTSPrincipals(t, s2, "ann", "ben")
		if _, err := s2.db.Exec(`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('delete-all')`); err != nil {
			t.Fatal(err)
		}
		if ok, err := s2.CheckSearchIndex(ctx); err != nil || ok {
			t.Fatalf("empty index over rows = %v, %v; want inconsistent", ok, err)
		}
	})
	t.Run("not checked while unavailable", func(t *testing.T) {
		s3, _ := openStorageTemp(t)
		if err := s3.MarkSearchIndexUnavailable(ctx); err != nil {
			t.Fatal(err)
		}
		if ok, err := s3.CheckSearchIndex(ctx); err != nil || !ok {
			t.Fatalf("unavailable = %v, %v", ok, err)
		}
	})
}

func TestBuilderSurvivesConcurrentIngest(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	const seeded = 60000
	base := time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC)
	mk := func(seq int, prefix string) Event {
		e := ftsEvent(fmt.Sprintf("%s%d", prefix, seq), uint64(seq), "user"+fmt.Sprint(seq%97), "SELECT", "dbo.t")
		e.OccurredAt = base.Add(time.Duration(seq) * time.Millisecond)
		return e
	}
	for from := 1; from <= seeded; from += 5000 {
		batch := make([]Event, 0, 5000)
		for i := from; i < from+5000 && i <= seeded; i++ {
			batch = append(batch, mk(i, "s"))
		}
		if _, _, _, err := s.InsertBatch(ctx, batch); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.ResetSearchIndex(ctx); err != nil {
		t.Fatal(err)
	}

	stop := make(chan struct{})
	insertErrs := make(chan error, 1)
	var inserted int
	done := make(chan struct{})
	go func() {
		defer close(done)
		seq := seeded
		for {
			select {
			case <-stop:
				return
			default:
			}
			batch := make([]Event, 0, 50)
			for i := 0; i < 50; i++ {
				seq++
				batch = append(batch, mk(seq, "c"))
			}
			if _, _, _, err := s.InsertBatch(ctx, batch); err != nil {
				insertErrs <- err
				return
			}
			inserted += 50
			time.Sleep(2 * time.Millisecond)
		}
	}()
	builderErr := error(nil)
	for {
		finished, err := s.BuildSearchIndexBatch(ctx, 500)
		if err != nil {
			builderErr = err
			break
		}
		if finished {
			break
		}
	}
	close(stop)
	<-done
	if builderErr != nil {
		t.Fatalf("builder error under concurrent ingest: %v", builderErr)
	}
	select {
	case err := <-insertErrs:
		t.Fatalf("insert error under concurrent build: %v", err)
	default:
	}
	if inserted == 0 {
		t.Fatal("no concurrent inserts happened")
	}
	if st, _ := s.SearchIndexStatus(ctx); st.State != SearchIndexReady {
		t.Fatalf("status = %+v", st)
	}
	if ok, err := s.CheckSearchIndex(ctx); err != nil || !ok {
		t.Fatalf("check = %v, %v", ok, err)
	}
}

func ftsTriggerCount(t *testing.T, s *Store) int {
	t.Helper()
	var n int
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'audit_events_fts_%'`).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

func withProbe(t *testing.T, fn func() error) {
	t.Helper()
	old := ftsProbe
	ftsProbe = fn
	t.Cleanup(func() { ftsProbe = old })
}

func TestOpenReconcilesTriggersWithFTS5Availability(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "r.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	seedFTSPrincipals(t, s, "ann", "ben")
	if ftsTriggerCount(t, s) != 4 {
		t.Fatal("fresh database must have 4 triggers")
	}
	_ = s.Close()

	t.Run("FTS5 missing: triggers dropped so inserts keep working", func(t *testing.T) {
		withProbe(t, func() error { return fmt.Errorf("no fts5") })
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if s.SearchIndexAvailable() || ftsTriggerCount(t, s) != 0 {
			t.Fatalf("available=%v triggers=%d", s.SearchIndexAvailable(), ftsTriggerCount(t, s))
		}
		if err := s.Insert(ctx, ftsEvent("late", 99, "zoe", "SELECT", "dbo.t")); err != nil {
			t.Fatalf("insert without fts5: %v", err)
		}
		if st, _ := s.SearchIndexStatus(ctx); st.State != SearchIndexUnavailable {
			t.Fatalf("state = %q", st.State)
		}
	})
	t.Run("FTS5 back: triggers recreated and index rebuilt", func(t *testing.T) {
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if !s.SearchIndexAvailable() || ftsTriggerCount(t, s) != 4 {
			t.Fatalf("available=%v triggers=%d", s.SearchIndexAvailable(), ftsTriggerCount(t, s))
		}
		st, _ := s.SearchIndexStatus(ctx)
		if st.State != SearchIndexBuilding || st.BuiltUpto != 0 || st.Target != 3 {
			t.Fatalf("status = %+v, want building 0/3", st)
		}
		buildAll(t, s, 10)
		if got := ftsRowCount(t, s, "zoe"); got != 1 {
			t.Fatalf("late row indexed = %d", got)
		}
		if ok, err := s.CheckSearchIndex(ctx); err != nil || !ok {
			t.Fatalf("check = %v, %v", ok, err)
		}
	})
	t.Run("state unavailable with FTS5 available recovers", func(t *testing.T) {
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		if err := s.MarkSearchIndexUnavailable(ctx); err != nil {
			t.Fatal(err)
		}
		_ = s.Close()
		s, err = Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if st, _ := s.SearchIndexStatus(ctx); st.State != SearchIndexBuilding {
			t.Fatalf("state = %q, want building", st.State)
		}
	})
}

func TestStatementQuerySearch(t *testing.T) {
	ctx := context.Background()
	seed := func(s *Store) {
		for i, stmt := range []string{"DROP TABLE dbo.orders", "select * from dbo.orders", "DROP INDEX ix1", "TRUNCATE TABLE t"} {
			e := ftsEvent(fmt.Sprintf("st%d", i), uint64(i+1), "u", "EXEC", "dbo.t")
			st := stmt
			e.Statement = &st
			if err := s.Insert(ctx, e); err != nil {
				t.Fatal(err)
			}
		}
	}
	ids := func(evs []Event) []string {
		out := []string{}
		for _, e := range evs {
			out = append(out, e.ID)
		}
		return out
	}
	fts, _ := openStorageTemp(t)
	seed(fts)
	like, _ := openStorageTemp(t)
	seed(like)
	if err := like.MarkSearchIndexUnavailable(ctx); err != nil {
		t.Fatal(err)
	}
	for q, want := range map[string][]string{
		"drop table": {"st0"}, "DROP": {"st2", "st0"}, "orders": {"st1", "st0"}, "dro": {"st2", "st0"}, "nothing": {},
	} {
		got, total, err := fts.QueryEvents(ctx, EventFilter{StatementQuery: q})
		if err != nil || !reflect.DeepEqual(ids(got), want) || total != len(want) {
			t.Fatalf("fts statement_q=%q got %v/%d err %v want %v", q, ids(got), total, err, want)
		}
		got, total, err = like.QueryEvents(ctx, EventFilter{StatementQuery: q})
		if err != nil || !reflect.DeepEqual(ids(got), want) && q != "dro" || total != len(want) {
			t.Fatalf("like statement_q=%q got %v/%d err %v want %v", q, ids(got), total, err, want)
		}
	}
	t.Run("punctuation uses substring and the exact filter is unchanged", func(t *testing.T) {
		got, _, err := fts.QueryEvents(ctx, EventFilter{StatementQuery: "dbo.ord"})
		if err != nil || len(got) != 2 {
			t.Fatalf("dbo.ord = %v %v", ids(got), err)
		}
		got, _, err = fts.QueryEvents(ctx, EventFilter{Statement: "drop index ix1"})
		if err != nil || !reflect.DeepEqual(ids(got), []string{"st2"}) {
			t.Fatalf("exact = %v %v", ids(got), err)
		}
	})
}
