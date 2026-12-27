package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
	"github.com/sqlaudit/control-plane/internal/version"
)

// archiver exports whole UTC days to the cold archive for the retention job.
type archiver struct {
	DataDir   string
	MasterKey []byte
	Version   string
	// AfterWrite is a failure-injection seam for tests; see archive.DayParams.
	AfterWrite func(gzTmpPath string) error
	// Hub receives archive.updated events; nil disables publishing.
	Hub *stream.Hub
}

func (a *archiver) version() string {
	if a.Version != "" {
		return a.Version
	}
	return version.Current()
}

// ensureArchiveKey creates or checks the signing key at startup. An unreadable
// key is logged and never aborts controld: ingest and the console must keep
// working, and archiving refuses to run (and to be enabled) until it is fixed.
func ensureArchiveKey(dataDir string, masterKey []byte, log *slog.Logger) {
	if _, err := archive.EnsureKey(dataDir, masterKey); err != nil {
		log.Error("archive signing key unavailable; cold archiving will not run until it is fixed", "error", err)
	}
}

// Events are never deleted by rowid: audit_events rowids are reused after a
// delete, so a range could remove a late event that was never archived.
// Deletion always works from the ids stored in a verified archive file.

// archiveBefore archives every whole UTC day that ends at or before floor and
// removes its rows from SQLite, oldest first, then archives events that
// arrived late for already archived days. A day's rows are deleted only after
// its files were written, re-read and verified; a failure is recorded for that
// day and stops the run (the next run retries it).
func (a *archiver) archiveBefore(ctx context.Context, st *store.Store, cfg store.ArchiveSettings, floor, now time.Time, log *slog.Logger) error {
	if cfg.Destination == "" {
		return errors.New("archiving is enabled but the destination folder is empty")
	}
	key, err := archive.EnsureKey(a.DataDir, a.MasterKey)
	if err != nil {
		return err
	}
	resumeErr := a.resumePending(ctx, st, key, log)
	for {
		day, ok, err := st.NextEventDayBefore(ctx, floor)
		if err != nil {
			return err
		}
		if !ok {
			break
		}
		if err := a.archiveUnit(ctx, st, key, cfg.Destination, day, 0, now, log); err != nil {
			return errors.Join(resumeErr, err)
		}
	}
	for {
		day, ok, err := st.NextLateDay(ctx)
		if err != nil {
			return err
		}
		if !ok {
			break
		}
		seq, err := st.NextSegmentSeq(ctx, day)
		if err != nil {
			return err
		}
		if err := a.archiveUnit(ctx, st, key, cfg.Destination, day, seq, now, log); err != nil {
			return errors.Join(resumeErr, err)
		}
	}
	return resumeErr
}

// resumePending finishes units a previous run verified but did not finish
// deleting, and re-checks units whose verification failed after they had been
// verified (their files may have been restored). Each is verified again first.
func (a *archiver) resumePending(ctx context.Context, st *store.Store, key *archive.Key, log *slog.Logger) error {
	var errs []error
	for _, status := range []string{store.ArchiveStatusVerified, store.ArchiveStatusFailed} {
		days, err := st.ListArchivedDays(ctx, status)
		if err != nil {
			return err
		}
		for _, d := range days {
			if status == store.ArchiveStatusFailed && d.Rows == 0 {
				continue // never verified: the normal loop re-exports it
			}
			errs = append(errs, a.removeUnit(ctx, st, key, d, 0, log))
		}
		segs, err := st.ListArchivedSegments(ctx, status)
		if err != nil {
			return err
		}
		for _, g := range segs {
			if status == store.ArchiveStatusFailed && g.Rows == 0 {
				continue
			}
			errs = append(errs, a.removeUnit(ctx, st, key, g.ArchivedDay, g.Seq, log))
		}
	}
	return errors.Join(errs...)
}

func putUnit(ctx context.Context, st *store.Store, d store.ArchivedDay, seq int) error {
	if seq == 0 {
		return st.PutArchivedDay(ctx, d)
	}
	return st.PutArchivedSegment(ctx, store.ArchivedSegment{ArchivedDay: d, Seq: seq})
}

func unitName(day string, seq int) string {
	if seq == 0 {
		return day
	}
	return fmt.Sprintf("%s.late-%d", day, seq)
}

// archiveUnit exports one day (seq 0) or one late segment, records it as
// verified and removes the exported events.
func (a *archiver) archiveUnit(ctx context.Context, st *store.Store, key *archive.Key, dest, day string, seq int, now time.Time, log *slog.Logger) error {
	rec, err := a.exportDay(ctx, st, key, dest, day, seq, now)
	if err != nil {
		// The cause is logged once here; the bounded reason is kept in the table.
		log.Error("archive: export failed, nothing deleted", "day", day, "segment", seq, "error", err)
		failed := store.ArchivedDay{Day: day, Status: store.ArchiveStatusFailed, Reason: err.Error()}
		if perr := putUnit(ctx, st, failed, seq); perr != nil {
			log.Error("archive: record failed export", "day", day, "segment", seq, "error", perr)
		}
		return fmt.Errorf("archive %s: %w", unitName(day, seq), err)
	}
	if err := putUnit(ctx, st, rec, seq); err != nil {
		return fmt.Errorf("archive %s: %w", unitName(day, seq), err)
	}
	return a.deleteExported(ctx, st, rec, seq, log)
}

// exportDay writes and verifies the files of a day or late segment and
// cross-checks the exported row count with the database. It returns the
// 'verified' record.
func (a *archiver) exportDay(ctx context.Context, st *store.Store, key *archive.Key, dest, day string, seq int, now time.Time) (store.ArchivedDay, error) {
	maxRowID, err := st.MaxEventRowID(ctx)
	if err != nil {
		return store.ArchivedDay{}, err
	}
	res, err := archive.WriteDay(ctx, archive.DayParams{
		Dest: dest, Day: day, Segment: seq, Key: key, Version: a.version(), Now: now.UTC(), AfterWrite: a.AfterWrite,
		Stream: func(ctx context.Context, emit func(store.Event) error) error {
			return st.StreamEventsInDay(ctx, day, maxRowID, emit)
		},
	})
	if err != nil {
		return store.ArchivedDay{}, err
	}
	inDB, err := st.CountEventsInDay(ctx, day, maxRowID)
	if err != nil {
		return store.ArchivedDay{}, err
	}
	if inDB != res.Manifest.RowCount {
		return store.ArchivedDay{}, fmt.Errorf("archived %d rows but the database holds %d for the day", res.Manifest.RowCount, inDB)
	}
	return store.ArchivedDay{
		Day: day, Rows: res.Manifest.RowCount, Bytes: res.Bytes, SHA256: res.Manifest.SHA256, Path: res.Path,
		MaxRowID: maxRowID, VerifiedAt: now.UTC(), Status: store.ArchiveStatusVerified,
	}, nil
}

// removeUnit verifies a recorded unit again (signature, hash, rows, and the
// hash recorded in the database) and only then deletes its events. When the
// files are missing or invalid nothing is deleted and the unit is marked failed.
func (a *archiver) removeUnit(ctx context.Context, st *store.Store, key *archive.Key, d store.ArchivedDay, seq int, log *slog.Logger) error {
	dest := archive.DestOf(d.Path)
	m, err := archive.VerifySegment(dest, d.Day, seq, key.Public())
	if err == nil && d.SHA256 != "" && m.SHA256 != d.SHA256 {
		err = fmt.Errorf("archive file hash %s differs from the recorded %s", m.SHA256, d.SHA256)
	}
	if err != nil {
		log.Error("archive: files failed verification, nothing deleted", "day", d.Day, "segment", seq, "path", d.Path, "error", err)
		d.Status = store.ArchiveStatusFailed
		d.Reason = "archive files failed verification before deleting events: " + err.Error()
		if perr := putUnit(ctx, st, d, seq); perr != nil {
			log.Error("archive: record failed verification", "day", d.Day, "segment", seq, "error", perr)
		}
		return fmt.Errorf("archive %s: %w", unitName(d.Day, seq), err)
	}
	d.Status, d.Reason = store.ArchiveStatusVerified, ""
	if err := putUnit(ctx, st, d, seq); err != nil {
		return fmt.Errorf("archive %s: %w", unitName(d.Day, seq), err)
	}
	return a.deleteExported(ctx, st, d, seq, log)
}

// deleteExported deletes, by id, the events listed in the verified archive file
// of the unit (and only those that fall in its day), then marks it archived.
func (a *archiver) deleteExported(ctx context.Context, st *store.Store, d store.ArchivedDay, seq int, log *slog.Logger) error {
	var deleted int64
	batch := make([]string, 0, retentionBatchSize)
	flush := func() error {
		n, err := st.DeleteEventsByID(ctx, d.Day, batch)
		deleted += n
		batch = batch[:0]
		return err
	}
	err := archive.ReadIDs(archive.DestOf(d.Path), d.Day, seq, func(id string) error {
		batch = append(batch, id)
		if len(batch) >= retentionBatchSize {
			return flush()
		}
		return nil
	})
	if err == nil {
		err = flush()
	}
	if err != nil {
		return fmt.Errorf("remove archived %s: %w", unitName(d.Day, seq), err)
	}
	d.Status = store.ArchiveStatusArchived
	if err := putUnit(ctx, st, d, seq); err != nil {
		return fmt.Errorf("remove archived %s: %w", unitName(d.Day, seq), err)
	}
	log.Info("archive: archived day and removed its events", "day", d.Day, "segment", seq, "rows", d.Rows, "deleted", deleted, "path", d.Path)
	if a.Hub != nil {
		a.Hub.Publish("archive.updated", map[string]any{"date": d.Day})
	}
	return nil
}
