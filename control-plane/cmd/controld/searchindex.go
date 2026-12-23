package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"path/filepath"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	searchIndexBatch = store.DefaultSearchIndexBatch
	// searchIndexPause yields to ingest between builder batches.
	searchIndexPause = 50 * time.Millisecond
	// searchIndexBusyBackoff and searchIndexMaxBackoff bound the retry delay
	// after a busy/locked error.
	searchIndexBusyBackoff = 100 * time.Millisecond
	searchIndexMaxBackoff  = 5 * time.Second
)

// runSearchIndexBuilder verifies FTS5 support and indexes the pre-existing
// events in bounded batches, resuming from the progress stored in settings.
// When FTS5 is unavailable it logs once, records the state and returns, so the
// LIKE search stays in use.
func runSearchIndexBuilder(ctx context.Context, st *store.Store, probe func() error, batch int, pause time.Duration, log *slog.Logger) {
	if err := probe(); err != nil || !st.SearchIndexAvailable() {
		if err == nil {
			err = errors.New("search index migration not applied")
		}
		log.Warn("full-text search unavailable; events search keeps using LIKE", "error", err)
		if err := st.MarkSearchIndexUnavailable(ctx); err != nil && !errors.Is(err, context.Canceled) {
			log.Error("record search index state failed", "error", err)
		}
		return
	}
	ok, err := st.CheckSearchIndex(ctx)
	if err != nil {
		log.Error("search index consistency check failed", "error", err)
		return
	}
	if !ok {
		log.Warn("search index inconsistent with events; rebuilding it from scratch")
		if err := st.ResetSearchIndex(ctx); err != nil {
			log.Error("reset search index failed", "error", err)
			return
		}
	}
	status, err := st.SearchIndexStatus(ctx)
	if err != nil {
		log.Error("read search index status failed", "error", err)
		return
	}
	if status.State != store.SearchIndexBuilding {
		return
	}
	log.Info("search index build started", "built_upto", status.BuiltUpto, "target", status.Target)
	buildSearchIndexLoop(ctx, st.BuildSearchIndexBatch, batch, pause, searchIndexBusyBackoff, log)
}

// buildSearchIndexLoop runs build until it reports done. A busy/locked error
// (ingest holding the write lock longer than the busy timeout) is transient:
// it is retried with exponential backoff starting at backoff, capped at
// searchIndexMaxBackoff. Any other error stops the build; progress is stored,
// so it resumes at next start.
func buildSearchIndexLoop(ctx context.Context, build func(context.Context, int) (bool, error), batch int, pause, backoff time.Duration, log *slog.Logger) {
	wait := backoff
	for {
		done, err := build(ctx, batch)
		delay := pause
		switch {
		case err == nil:
			wait = backoff
		case store.IsBusyError(err) && ctx.Err() == nil:
			log.Warn("search index build busy; retrying", "error", err, "retry_in", wait)
			delay = wait
			wait = min(wait*2, searchIndexMaxBackoff)
		default:
			if !errors.Is(err, context.Canceled) {
				log.Error("search index build failed; it resumes at next start", "error", err)
			}
			return
		}
		if err == nil && done {
			log.Info("search index ready")
			return
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(delay):
		}
	}
}

// resetRestoredSearchIndex schedules a full search index rebuild for the
// database just restored into dataDir: a backup is made with VACUUM INTO,
// which may renumber audit_events rowids and so invalidate the index. It is
// best effort (the startup consistency check is the safety net) and reports
// problems on out instead of failing the restore that already completed.
func resetRestoredSearchIndex(dataDir string, out io.Writer) {
	st, err := store.OpenExisting(filepath.Join(dataDir, backupDBEntry))
	if err != nil {
		fmt.Fprintf(out, "warning: could not reset the search index of the restored database (it is checked at next start): %v\n", err)
		return
	}
	defer func() { _ = st.Close() }()
	if err := st.ResetSearchIndex(context.Background()); err != nil {
		fmt.Fprintf(out, "warning: could not reset the search index of the restored database (it is checked at next start): %v\n", err)
	}
}
