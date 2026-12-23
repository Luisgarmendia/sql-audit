package main

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestRunSearchIndexBuilderUnavailableLogsOnceAndKeepsLike(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	var buf bytes.Buffer
	log := slog.New(slog.NewTextHandler(&buf, nil))
	runSearchIndexBuilder(ctx, st, func() error { return errors.New("no fts5") }, 10, 0, log)
	if got := strings.Count(buf.String(), "full-text search unavailable"); got != 1 {
		t.Fatalf("unavailable logged %d times, want 1: %s", got, buf.String())
	}
	if s, _ := st.SearchIndexStatus(ctx); s.State != store.SearchIndexUnavailable {
		t.Fatalf("state = %q, want unavailable", s.State)
	}
}

func TestRunSearchIndexBuilderIndexesBacklogInBatches(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "audit.db")
	st, err := store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	at := time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC)
	for i := 1; i <= 7; i++ {
		e := retentionEvent(fmt.Sprintf("e%d", i), uint64(i), at.Add(time.Duration(i)*time.Second))
		e.Principal = "backlogger"
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.Close(); err != nil {
		t.Fatal(err)
	}
	// Turn the rows into a pre-index backlog the way a database upgraded from 0021 looks.
	raw, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('delete-all')`,
		`UPDATE settings SET value = '7' WHERE key = 'search.fts_build_target'`,
		`UPDATE settings SET value = '0' WHERE key = 'search.fts_built_upto'`,
		`UPDATE settings SET value = 'building' WHERE key = 'search.fts_state'`,
	} {
		if _, err := raw.Exec(q); err != nil {
			t.Fatal(err)
		}
	}
	_ = raw.Close()

	st, err = store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	var buf bytes.Buffer
	runSearchIndexBuilder(ctx, st, store.ProbeFTS5, 3, 0, slog.New(slog.NewTextHandler(&buf, nil)))
	s, err := st.SearchIndexStatus(ctx)
	if err != nil || s.State != store.SearchIndexReady || s.Percent != 100 {
		t.Fatalf("status = %+v, %v", s, err)
	}
	_, total, err := st.QueryEvents(ctx, store.EventFilter{Query: "backlogger"})
	if err != nil || total != 7 {
		t.Fatalf("search after build total = %d, %v; want 7", total, err)
	}
	if !strings.Contains(buf.String(), "search index ready") {
		t.Fatalf("missing ready log: %s", buf.String())
	}
}

func TestRunSearchIndexBuilderResetsInconsistentIndex(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "audit.db")
	st, err := store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	at := time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC)
	for i, p := range []string{"ann", "ben", "cat"} {
		e := retentionEvent(fmt.Sprintf("e%d", i), uint64(i+1), at.Add(time.Duration(i)*time.Second))
		e.Principal = p
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	if ok, err := st.CheckSearchIndex(ctx); err != nil || !ok {
		t.Fatalf("precondition: %v %v", ok, err)
	}
	raw, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := raw.Exec(`INSERT INTO audit_events_fts (audit_events_fts) VALUES ('delete-all')`); err != nil {
		t.Fatal(err)
	}
	_ = raw.Close()
	var buf bytes.Buffer
	runSearchIndexBuilder(ctx, st, store.ProbeFTS5, 2, 0, slog.New(slog.NewTextHandler(&buf, nil)))
	if !strings.Contains(buf.String(), "search index inconsistent") {
		t.Fatalf("missing inconsistency log: %s", buf.String())
	}
	if s, _ := st.SearchIndexStatus(ctx); s.State != store.SearchIndexReady {
		t.Fatalf("status after rebuild = %+v", s)
	}
	if _, total, err := st.QueryEvents(ctx, store.EventFilter{Query: "ben"}); err != nil || total != 1 {
		t.Fatalf("search after rebuild total=%d err=%v", total, err)
	}
}

func TestResetRestoredSearchIndex(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	st, err := store.Open(filepath.Join(dir, "controld.db"))
	if err != nil {
		t.Fatal(err)
	}
	e := retentionEvent("e1", 1, time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC))
	if err := st.Insert(ctx, e); err != nil {
		t.Fatal(err)
	}
	if err := st.Close(); err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	resetRestoredSearchIndex(dir, &out)
	st, err = store.Open(filepath.Join(dir, "controld.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	if s, _ := st.SearchIndexStatus(ctx); s.State != store.SearchIndexBuilding || s.BuiltUpto != 0 || s.Target != 1 {
		t.Fatalf("restored status = %+v, want building 0/1", s)
	}
	t.Run("a database that cannot be opened is reported, not fatal", func(t *testing.T) {
		bad := t.TempDir()
		if err := os.WriteFile(filepath.Join(bad, "controld.db"), []byte("not sqlite"), 0o600); err != nil {
			t.Fatal(err)
		}
		var o bytes.Buffer
		resetRestoredSearchIndex(bad, &o)
		if !strings.Contains(o.String(), "search index") {
			t.Fatalf("no warning: %q", o.String())
		}
	})
}

// realDBBytes returns the bytes of a valid, empty controld database.
func realDBBytes(t *testing.T) []byte {
	t.Helper()
	path := filepath.Join(t.TempDir(), "controld.db")
	st, err := store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := st.Close(); err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestBuildSearchIndexLoopRetriesBusyWithBackoff(t *testing.T) {
	calls := 0
	busy := errors.New("database is locked (5) (SQLITE_BUSY)")
	build := func(context.Context, int) (bool, error) {
		calls++
		if calls <= 3 {
			return false, busy
		}
		return calls >= 5, nil
	}
	var buf bytes.Buffer
	buildSearchIndexLoop(context.Background(), build, 10, 0, time.Millisecond, slog.New(slog.NewTextHandler(&buf, nil)))
	if calls != 5 || !strings.Contains(buf.String(), "search index ready") || strings.Contains(buf.String(), "build failed") {
		t.Fatalf("calls=%d log=%s", calls, buf.String())
	}
	t.Run("other errors stop the build", func(t *testing.T) {
		calls := 0
		var buf bytes.Buffer
		buildSearchIndexLoop(context.Background(), func(context.Context, int) (bool, error) {
			calls++
			return false, errors.New("disk I/O error")
		}, 10, 0, time.Millisecond, slog.New(slog.NewTextHandler(&buf, nil)))
		if calls != 1 || !strings.Contains(buf.String(), "build failed") {
			t.Fatalf("calls=%d log=%s", calls, buf.String())
		}
	})
}
