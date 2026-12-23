package main

import (
	"bytes"
	"context"
	"database/sql"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

var archiveNow = time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)

type archiveEnv struct {
	st      *store.Store
	dbPath  string
	dest    string
	ar      *archiver
	log     *slog.Logger
	logs    *bytes.Buffer
	dataDir string
}

// newArchiveEnv seeds a 30-day hot window: three events on 2026-01-01, two on
// 2026-01-02, one at 2026-02-08 08:00 (same UTC day as the cutoff, before it)
// and one recent event.
func newArchiveEnv(t *testing.T, enabled bool) *archiveEnv {
	t.Helper()
	ctx := context.Background()
	dbPath := filepath.Join(t.TempDir(), "audit.db")
	st, err := store.Open(dbPath)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	env := &archiveEnv{st: st, dbPath: dbPath, dest: t.TempDir(), dataDir: t.TempDir(), logs: &bytes.Buffer{}}
	env.log = slog.New(slog.NewTextHandler(env.logs, nil))
	env.ar = &archiver{DataDir: env.dataDir, MasterKey: bytes.Repeat([]byte{3}, 32), Version: "test"}
	if err := st.SetRetentionDays(ctx, 30); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveArchiveSettings(ctx, store.ArchiveSettings{Enabled: enabled, Destination: env.dest}); err != nil {
		t.Fatal(err)
	}
	ev := func(id string, seq uint64, p string, at time.Time) store.Event {
		e := retentionEvent(id, seq, at)
		e.Principal = p
		return e
	}
	jan1 := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	if _, _, _, err := st.InsertBatch(ctx, []store.Event{
		ev("j1a", 1, "oldjan1", jan1),
		ev("j1b", 2, "oldjan1", jan1.Add(10*time.Hour)),
		ev("j1c", 3, "oldjan1", jan1.Add(24*time.Hour-time.Nanosecond)),
		ev("j2a", 4, "oldjan2", jan1.Add(24*time.Hour)),
		ev("j2b", 5, "oldjan2", jan1.Add(30*time.Hour)),
		ev("cutday", 6, "cutday", time.Date(2026, 2, 8, 8, 0, 0, 0, time.UTC)),
		ev("recent", 7, "recentuser", archiveNow.AddDate(0, 0, -1)),
	}); err != nil {
		t.Fatal(err)
	}
	return env
}

func (e *archiveEnv) run(t *testing.T) error {
	t.Helper()
	return runRetentionOnce(context.Background(), e.st, func() time.Time { return archiveNow }, e.log, e.ar)
}

func (e *archiveEnv) remaining(t *testing.T) map[string]bool {
	t.Helper()
	evs, _, err := e.st.QueryEvents(context.Background(), store.EventFilter{Limit: store.MaxEventLimit})
	if err != nil {
		t.Fatal(err)
	}
	out := map[string]bool{}
	for _, ev := range evs {
		out[ev.ID] = true
	}
	return out
}

func (e *archiveEnv) day(t *testing.T, day string) store.ArchivedDay {
	t.Helper()
	d, ok, err := e.st.GetArchivedDay(context.Background(), day)
	if err != nil || !ok {
		t.Fatalf("archived day %s: ok=%v err=%v", day, ok, err)
	}
	return d
}

func TestArchiveRunExportsVerifiesThenDeletes(t *testing.T) {
	env := newArchiveEnv(t, true)
	if err := env.run(t); err != nil {
		t.Fatalf("run: %v", err)
	}
	key, err := archive.EnsureKey(env.dataDir, env.ar.MasterKey)
	if err != nil {
		t.Fatal(err)
	}
	for day, rows := range map[string]int64{"2026-01-01": 3, "2026-01-02": 2} {
		m, err := archive.VerifyDay(env.dest, day, key.Public())
		if err != nil || m.RowCount != rows || m.ControldVersion != "test" {
			t.Fatalf("verify %s = %+v, %v", day, m, err)
		}
		d := env.day(t, day)
		if d.Status != store.ArchiveStatusArchived || d.Rows != rows || d.SHA256 != m.SHA256 || d.Bytes <= 0 ||
			d.Path != filepath.Join(env.dest, "2026", day+".jsonl.gz") || !d.VerifiedAt.Equal(archiveNow) {
			t.Fatalf("archived day %s = %+v", day, d)
		}
	}
	m, _ := archive.VerifyDay(env.dest, "2026-01-01", key.Public())
	if m.FirstEventID != "j1a" || m.LastEventID != "j1c" {
		t.Fatalf("first/last = %s/%s", m.FirstEventID, m.LastEventID)
	}
	left := env.remaining(t)
	if len(left) != 2 || !left["cutday"] || !left["recent"] {
		t.Fatalf("remaining = %v, want cutday (inside the partial cutoff day) and recent", left)
	}
	if _, err := os.Stat(filepath.Join(env.dest, "2026", "2026-02-08.jsonl.gz")); !os.IsNotExist(err) {
		t.Fatalf("partial cutoff day was exported: %v", err)
	}
	// FTS stays consistent: archived words are gone, remaining ones still match.
	for q, want := range map[string]int{"oldjan1": 0, "oldjan2": 0, "recentuser": 1, "cutday": 1} {
		if _, total, err := env.st.QueryEvents(context.Background(), store.EventFilter{Query: q, Limit: 10}); err != nil || total != want {
			t.Fatalf("search %q total = %d, %v; want %d", q, total, err, want)
		}
	}
}

func TestArchiveRunIsIdempotentAndNeverReExportsVerifiedDay(t *testing.T) {
	env := newArchiveEnv(t, true)
	if err := env.run(t); err != nil {
		t.Fatal(err)
	}
	gz := filepath.Join(env.dest, "2026", "2026-01-01.jsonl.gz")
	before, err := os.Stat(gz)
	if err != nil {
		t.Fatal(err)
	}
	manBefore, _ := os.ReadFile(filepath.Join(env.dest, "2026", "2026-01-01.manifest.json"))
	env.logs.Reset()
	if err := env.run(t); err != nil {
		t.Fatalf("second run: %v", err)
	}
	after, _ := os.Stat(gz)
	manAfter, _ := os.ReadFile(filepath.Join(env.dest, "2026", "2026-01-01.manifest.json"))
	if !before.ModTime().Equal(after.ModTime()) || before.Size() != after.Size() || !bytes.Equal(manBefore, manAfter) {
		t.Fatal("verified day was exported again")
	}
	if strings.Contains(env.logs.String(), "archived day") {
		t.Fatalf("second run archived something: %s", env.logs.String())
	}
}

func (e *archiveEnv) insertLate(t *testing.T, id string, seq uint64, at time.Time) {
	t.Helper()
	if _, _, _, err := e.st.InsertBatch(context.Background(), []store.Event{retentionEvent(id, seq, at)}); err != nil {
		t.Fatal(err)
	}
}

func segmentIDs(t *testing.T, dest, day string, seq int) []string {
	t.Helper()
	var ids []string
	if err := archive.ReadIDs(dest, day, seq, func(id string) error { ids = append(ids, id); return nil }); err != nil {
		t.Fatalf("read ids of %s segment %d: %v", day, seq, err)
	}
	return ids
}

func TestArchiveLateEventsGoToSignedSupplementalSegment(t *testing.T) {
	env := newArchiveEnv(t, true)
	if err := env.run(t); err != nil {
		t.Fatal(err)
	}
	key, _ := archive.EnsureKey(env.dataDir, env.ar.MasterKey)
	mainGz := filepath.Join(env.dest, "2026", "2026-01-01.jsonl.gz")
	mainBefore, _ := os.ReadFile(mainGz)

	env.insertLate(t, "late1", 90, time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC))
	env.insertLate(t, "late2", 91, time.Date(2026, 1, 1, 13, 0, 0, 0, time.UTC))
	if n, err := env.st.PendingLateRows(context.Background()); err != nil || n != 2 {
		t.Fatalf("pending late rows = %d, %v; want 2", n, err)
	}
	if err := env.run(t); err != nil {
		t.Fatalf("run with late events: %v", err)
	}
	m, err := archive.VerifySegment(env.dest, "2026-01-01", 1, key.Public())
	if err != nil || m.RowCount != 2 || m.Segment != 1 {
		t.Fatalf("segment 1 = %+v, %v", m, err)
	}
	if got := strings.Join(segmentIDs(t, env.dest, "2026-01-01", 1), ","); got != "late1,late2" {
		t.Fatalf("segment ids = %s", got)
	}
	if _, err := os.Stat(filepath.Join(env.dest, "2026", "2026-01-01.late-1.manifest.sig")); err != nil {
		t.Fatal(err)
	}
	left := env.remaining(t)
	if left["late1"] || left["late2"] {
		t.Fatalf("archived late events still in SQLite: %v", left)
	}
	if n, _ := env.st.PendingLateRows(context.Background()); n != 0 {
		t.Fatalf("pending late rows = %d after archiving", n)
	}
	if mainAfter, _ := os.ReadFile(mainGz); !bytes.Equal(mainBefore, mainAfter) {
		t.Fatal("main day file was rewritten")
	}
	// Idempotent, and a later late event gets the next segment.
	if err := env.run(t); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(env.dest, "2026", "2026-01-01.late-2.jsonl.gz")); !os.IsNotExist(err) {
		t.Fatalf("empty second segment created: %v", err)
	}
	env.insertLate(t, "late3", 92, time.Date(2026, 1, 1, 14, 0, 0, 0, time.UTC))
	if err := env.run(t); err != nil {
		t.Fatal(err)
	}
	if got := strings.Join(segmentIDs(t, env.dest, "2026-01-01", 2), ","); got != "late3" {
		t.Fatalf("segment 2 ids = %s", got)
	}
	if env.remaining(t)["late3"] {
		t.Fatal("late3 not removed after archiving")
	}
}

func TestArchiveLateSegmentFailureKeepsEventsAndPendingCount(t *testing.T) {
	env := newArchiveEnv(t, true)
	if err := env.run(t); err != nil {
		t.Fatal(err)
	}
	env.insertLate(t, "late1", 90, time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC))
	env.ar.AfterWrite = func(gzTmp string) error { return os.WriteFile(gzTmp, []byte("bad"), 0o600) }
	if err := env.run(t); err == nil {
		t.Fatal("corrupted late segment = nil error")
	}
	if !env.remaining(t)["late1"] {
		t.Fatal("late event deleted although its segment failed")
	}
	if n, _ := env.st.PendingLateRows(context.Background()); n != 1 {
		t.Fatalf("pending late rows = %d, want 1", n)
	}
	env.ar.AfterWrite = nil
	if err := env.run(t); err != nil {
		t.Fatalf("retry: %v", err)
	}
	if env.remaining(t)["late1"] {
		t.Fatal("late event not archived on retry")
	}
}

// sealedVerifiedDay exports a day through the archiver itself and records it as
// verified, the state a crash between recording and deleting leaves behind.
func (e *archiveEnv) sealedVerifiedDay(t *testing.T, day string) store.ArchivedDay {
	t.Helper()
	key, err := archive.EnsureKey(e.dataDir, e.ar.MasterKey)
	if err != nil {
		t.Fatal(err)
	}
	rec, err := e.ar.exportDay(context.Background(), e.st, key, e.dest, day, 0, archiveNow)
	if err != nil {
		t.Fatal(err)
	}
	if err := e.st.PutArchivedDay(context.Background(), rec); err != nil {
		t.Fatal(err)
	}
	return rec
}

func TestArchiveResumeNeverDeletesLateEventAfterRowidReuse(t *testing.T) {
	env := newArchiveEnv(t, true)
	env.insertLate(t, "j1z", 50, time.Date(2026, 1, 1, 20, 0, 0, 0, time.UTC)) // highest rowid, in the day
	rec := env.sealedVerifiedDay(t, "2026-01-01")
	db, err := sql.Open("sqlite", env.dbPath)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	// Crash mid-delete: the top row is gone, then a late event reuses its rowid.
	if _, err := db.Exec(`DELETE FROM audit_events WHERE id = 'j1z'`); err != nil {
		t.Fatal(err)
	}
	env.insertLate(t, "late", 51, time.Date(2026, 1, 1, 21, 0, 0, 0, time.UTC))
	var rowid int64
	if err := db.QueryRow(`SELECT rowid FROM audit_events WHERE id = 'late'`).Scan(&rowid); err != nil || rowid != rec.MaxRowID {
		t.Fatalf("late rowid = %d (%v), want the reused %d", rowid, err, rec.MaxRowID)
	}
	if err := env.run(t); err != nil {
		t.Fatalf("run: %v", err)
	}
	key, _ := archive.EnsureKey(env.dataDir, env.ar.MasterKey)
	if _, err := archive.VerifySegment(env.dest, "2026-01-01", 1, key.Public()); err != nil {
		t.Fatalf("late event was removed without a verified late segment: %v", err)
	}
	if got := strings.Join(segmentIDs(t, env.dest, "2026-01-01", 1), ","); got != "late" {
		t.Fatalf("late segment ids = %q, want late", got)
	}
	if d := env.day(t, "2026-01-01"); d.Status != store.ArchiveStatusArchived {
		t.Fatalf("day = %+v", d)
	}
}

func TestArchiveResumeWithMissingFilesDeletesNothing(t *testing.T) {
	env := newArchiveEnv(t, true)
	env.sealedVerifiedDay(t, "2026-01-01")
	if err := os.RemoveAll(filepath.Join(env.dest, "2026")); err != nil {
		t.Fatal(err)
	}
	if err := env.run(t); err == nil {
		t.Fatal("resume without archive files = nil error")
	}
	left := env.remaining(t)
	if !left["j1a"] || !left["j1b"] || !left["j1c"] {
		t.Fatalf("rows deleted although the archive files are gone: %v", left)
	}
	d := env.day(t, "2026-01-01")
	if d.Status != store.ArchiveStatusFailed || d.Reason == "" {
		t.Fatalf("day = %+v, want failed with a reason", d)
	}
	// The failed day is not re-exported from a partial table (it has rows
	// recorded); once the files are valid again the next run finishes it.
	if _, err := os.Stat(filepath.Join(env.dest, "2026", "2026-01-01.jsonl.gz")); !os.IsNotExist(err) {
		t.Fatalf("day re-exported over a failed verification: %v", err)
	}
}

func TestArchiveCrashAfterRenameBeforeRecord(t *testing.T) {
	env := newArchiveEnv(t, true)
	key, _ := archive.EnsureKey(env.dataDir, env.ar.MasterKey)
	// Final files exist (crash after rename) but nothing was recorded.
	max, _ := env.st.MaxEventRowID(context.Background())
	if _, err := archive.WriteDay(context.Background(), archive.DayParams{
		Dest: env.dest, Day: "2026-01-01", Key: key, Version: "old", Now: archiveNow,
		Stream: func(ctx context.Context, emit func(store.Event) error) error {
			return env.st.StreamEventsInDay(ctx, "2026-01-01", max, emit)
		},
	}); err != nil {
		t.Fatal(err)
	}
	if _, ok, _ := env.st.GetArchivedDay(context.Background(), "2026-01-01"); ok {
		t.Fatal("precondition: day must not be recorded")
	}
	if err := env.run(t); err != nil {
		t.Fatalf("run after crash: %v", err)
	}
	m, err := archive.VerifyDay(env.dest, "2026-01-01", key.Public())
	if err != nil || m.RowCount != 3 || m.ControldVersion != "test" {
		t.Fatalf("re-exported day = %+v, %v", m, err)
	}
	if left := env.remaining(t); left["j1a"] || env.day(t, "2026-01-01").Status != store.ArchiveStatusArchived {
		t.Fatalf("day not finished after crash recovery: %v", left)
	}
}

func TestArchiveDayBoundariesUTC(t *testing.T) {
	env := newArchiveEnv(t, true)
	zone := time.FixedZone("UTC+2", 2*3600)
	ctx := context.Background()
	if _, _, _, err := env.st.InsertBatch(ctx, []store.Event{
		retentionEvent("lastns", 20, time.Date(2025, 12, 30, 23, 59, 59, 999999999, time.UTC)),
		retentionEvent("midnight", 21, time.Date(2025, 12, 31, 0, 0, 0, 0, time.UTC)),
		// 01:30 at UTC+2 on Dec 31 is 23:30 UTC on Dec 30.
		retentionEvent("zoned", 22, time.Date(2025, 12, 31, 1, 30, 0, 0, zone)),
	}); err != nil {
		t.Fatal(err)
	}
	if err := env.run(t); err != nil {
		t.Fatal(err)
	}
	key, _ := archive.EnsureKey(env.dataDir, env.ar.MasterKey)
	ids := func(day string) string {
		if _, err := archive.VerifyDay(env.dest, day, key.Public()); err != nil {
			t.Fatalf("verify %s: %v", day, err)
		}
		return strings.Join(segmentIDs(t, env.dest, day, 0), ",")
	}
	if got := ids("2025-12-30"); got != "zoned,lastns" {
		t.Fatalf("2025-12-30 = %s, want zoned,lastns", got)
	}
	if got := ids("2025-12-31"); got != "midnight" {
		t.Fatalf("2025-12-31 = %s, want midnight", got)
	}
	if got := ids("2026-01-01"); !strings.HasPrefix(got, "j1a") {
		t.Fatalf("2026-01-01 = %s", got)
	}
	if _, err := os.Stat(filepath.Join(env.dest, "2025", "2025-12-30.jsonl.gz")); err != nil {
		t.Fatal(err)
	}
}

func TestEnsureArchiveKeyAtStartNeverAborts(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, archive.KeyFileName), []byte("corrupt"), 0o600); err != nil {
		t.Fatal(err)
	}
	var logs bytes.Buffer
	ensureArchiveKey(dir, bytes.Repeat([]byte{3}, 32), slog.New(slog.NewTextHandler(&logs, nil)))
	if !strings.Contains(logs.String(), "archive signing key") || !strings.Contains(logs.String(), "level=ERROR") {
		t.Fatalf("unreadable key not logged: %s", logs.String())
	}
	if b, _ := os.ReadFile(filepath.Join(dir, archive.KeyFileName)); string(b) != "corrupt" {
		t.Fatal("unreadable key file was overwritten")
	}
}

func TestArchiveFailureDeletesNothingAndRetries(t *testing.T) {
	env := newArchiveEnv(t, true)
	blocker := filepath.Join(t.TempDir(), "file")
	if err := os.WriteFile(blocker, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := env.st.SaveArchiveSettings(context.Background(), store.ArchiveSettings{Enabled: true, Destination: filepath.Join(blocker, "sub")}); err != nil {
		t.Fatal(err)
	}
	if err := env.run(t); err == nil {
		t.Fatal("run with unwritable destination = nil error")
	}
	if left := env.remaining(t); len(left) != 7 {
		t.Fatalf("failed run deleted events: %v", left)
	}
	d := env.day(t, "2026-01-01")
	if d.Status != store.ArchiveStatusFailed || d.Reason == "" || len(d.Reason) > store.MaxArchiveReasonLen {
		t.Fatalf("failed day = %+v", d)
	}
	if !strings.Contains(env.logs.String(), "2026-01-01") {
		t.Fatalf("failure not logged: %s", env.logs.String())
	}
	// Destination fixed: the next run retries and succeeds.
	if err := env.st.SaveArchiveSettings(context.Background(), store.ArchiveSettings{Enabled: true, Destination: env.dest}); err != nil {
		t.Fatal(err)
	}
	if err := env.run(t); err != nil {
		t.Fatalf("retry: %v", err)
	}
	if d := env.day(t, "2026-01-01"); d.Status != store.ArchiveStatusArchived || d.Reason != "" {
		t.Fatalf("retried day = %+v", d)
	}
	if left := env.remaining(t); len(left) != 2 {
		t.Fatalf("remaining after retry = %v", left)
	}
}

func TestArchiveCorruptedWriteDeletesNothing(t *testing.T) {
	env := newArchiveEnv(t, true)
	env.ar.AfterWrite = func(gzTmp string) error {
		return os.WriteFile(gzTmp, []byte("garbage"), 0o600)
	}
	if err := env.run(t); err == nil {
		t.Fatal("corrupted write = nil error")
	}
	if left := env.remaining(t); len(left) != 7 {
		t.Fatalf("corrupted export deleted events: %v", left)
	}
	if d := env.day(t, "2026-01-01"); d.Status != store.ArchiveStatusFailed || !strings.Contains(d.Reason, "sha256") {
		t.Fatalf("day = %+v, want failed with a sha256 reason", d)
	}
	if entries, _ := os.ReadDir(filepath.Join(env.dest, "2026")); len(entries) != 0 {
		t.Fatalf("corrupted export left files: %v", entries)
	}
}

func TestArchiveResumesDeletionOfVerifiedDay(t *testing.T) {
	env := newArchiveEnv(t, true)
	env.sealedVerifiedDay(t, "2026-01-01")
	// An unreachable destination proves day 1 is not exported again.
	blocker := filepath.Join(t.TempDir(), "file")
	if err := os.WriteFile(blocker, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := env.st.SaveArchiveSettings(context.Background(), store.ArchiveSettings{Enabled: true, Destination: filepath.Join(blocker, "x")}); err != nil {
		t.Fatal(err)
	}
	_ = env.run(t) // 2026-01-02 fails (destination gone); 2026-01-01 must still be finished first
	left := env.remaining(t)
	if left["j1a"] || left["j1b"] || left["j1c"] {
		t.Fatalf("verified day rows were not removed: %v", left)
	}
	if d := env.day(t, "2026-01-01"); d.Status != store.ArchiveStatusArchived {
		t.Fatalf("day 1 = %+v, want archived", d)
	}
	if !left["j2a"] || !left["j2b"] {
		t.Fatalf("unverified day was deleted: %v", left)
	}
}

func TestArchiveEnabledWithoutSigningKeyDeletesNothing(t *testing.T) {
	env := newArchiveEnv(t, true)
	err := runRetentionOnce(context.Background(), env.st, func() time.Time { return archiveNow }, env.log)
	if err == nil {
		t.Fatal("archiving without a signing key = nil error")
	}
	if left := env.remaining(t); len(left) != 7 {
		t.Fatalf("deleted events without archiving: %v", left)
	}
}

func TestArchiveDisabledKeepsDeleteBehaviour(t *testing.T) {
	env := newArchiveEnv(t, false)
	if err := env.run(t); err != nil {
		t.Fatal(err)
	}
	left := env.remaining(t)
	if len(left) != 1 || !left["recent"] {
		t.Fatalf("remaining = %v, want only recent (everything before the cutoff instant deleted)", left)
	}
	if entries, _ := os.ReadDir(env.dest); len(entries) != 0 {
		t.Fatalf("disabled archiving wrote files: %v", entries)
	}
}
