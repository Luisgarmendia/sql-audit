package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"sync"
	"unicode"
)

// Search index states stored in settings under search.fts_state.
const (
	SearchIndexBuilding    = "building"
	SearchIndexReady       = "ready"
	SearchIndexUnavailable = "unavailable"

	// DefaultSearchIndexBatch is the default number of rowids indexed per
	// builder transaction.
	DefaultSearchIndexBatch = 2000

	ftsStateKey  = "search.fts_state"
	ftsBuiltKey  = "search.fts_built_upto"
	ftsTargetKey = "search.fts_build_target"

	ftsMigrationName = "0022_events_fts.sql"
	// maxFTSTerms bounds the terms taken from one q so a huge input cannot
	// build an unbounded MATCH expression.
	maxFTSTerms = 16
	// ftsSearchColumns restricts q to the columns the LIKE search covers
	// (the statement column is indexed but searched through its own filter).
	ftsSearchColumns = `{principal action client_host object_name database_name application_name} : `
	// ftsStatementColumns restricts a MATCH to the statement text.
	ftsStatementColumns = `{statement} : `
)

var (
	// ftsProbe is overridable in tests.
	ftsProbe  = ProbeFTS5
	probeOnce sync.Once
	probeErr  error
)

// ProbeFTS5 reports whether this SQLite build supports FTS5. The result is
// computed once per process.
func ProbeFTS5() error {
	probeOnce.Do(func() {
		db, err := sql.Open("sqlite", ":memory:")
		if err != nil {
			probeErr = fmt.Errorf("probe fts5: %w", err)
			return
		}
		defer func() { _ = db.Close() }()
		db.SetMaxOpenConns(1)
		if _, err := db.Exec(`CREATE VIRTUAL TABLE fts5_probe USING fts5(x)`); err != nil {
			probeErr = fmt.Errorf("probe fts5: %w", err)
		}
	})
	return probeErr
}

// SearchIndexAvailable reports whether the FTS5 index exists in this database
// (the SQLite build supports FTS5 and the migration was applied).
func (s *Store) SearchIndexAvailable() bool { return s.ftsAvailable }

// SearchIndexStatus is the state and progress of the full-text index.
type SearchIndexStatus struct {
	State     string
	BuiltUpto int64
	Target    int64
	// Percent is 0-100 of the rows that existed at migration time indexed so far.
	Percent int
}

// SearchIndexStatus reads the index state; unavailable when the index does not
// exist in this database.
func (s *Store) SearchIndexStatus(ctx context.Context) (SearchIndexStatus, error) {
	vals, err := s.ftsSettings(ctx, s.db)
	if err != nil {
		return SearchIndexStatus{}, err
	}
	st := SearchIndexStatus{State: vals[ftsStateKey]}
	if st.State == "" {
		st.State = SearchIndexUnavailable
	}
	st.BuiltUpto, _ = strconv.ParseInt(vals[ftsBuiltKey], 10, 64)
	st.Target, _ = strconv.ParseInt(vals[ftsTargetKey], 10, 64)
	switch {
	case st.State == SearchIndexReady:
		st.Percent = 100
	case st.Target > 0:
		st.Percent = int(min(st.BuiltUpto, st.Target) * 100 / st.Target)
		if st.Percent > 99 {
			st.Percent = 99
		}
	}
	return st, nil
}

type settingsQuerier interface {
	QueryContext(ctx context.Context, query string, args ...any) (*sql.Rows, error)
}

func (s *Store) ftsSettings(ctx context.Context, q settingsQuerier) (map[string]string, error) {
	rows, err := q.QueryContext(ctx, `SELECT key, value FROM settings WHERE key LIKE 'search.fts_%'`)
	if err != nil {
		return nil, fmt.Errorf("read search index settings: %w", err)
	}
	defer rows.Close()
	vals := map[string]string{}
	for rows.Next() {
		var k, v string
		if err := rows.Scan(&k, &v); err != nil {
			return nil, fmt.Errorf("scan search index settings: %w", err)
		}
		vals[k] = v
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate search index settings: %w", err)
	}
	return vals, nil
}

// MarkSearchIndexUnavailable records that the index cannot be used so searches
// use the LIKE fallback.
func (s *Store) MarkSearchIndexUnavailable(ctx context.Context) error {
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, ftsStateKey, SearchIndexUnavailable); err != nil {
		return fmt.Errorf("mark search index unavailable: %w", err)
	}
	return nil
}

// BuildSearchIndexBatch indexes the next at most batch rowids of the rows that
// existed when the index was created, in one short transaction, advancing
// search.fts_built_upto atomically. It reports done=true when nothing is left
// to build (state ready) or the index is not being built.
func (s *Store) BuildSearchIndexBatch(ctx context.Context, batch int) (done bool, err error) {
	if batch <= 0 {
		batch = DefaultSearchIndexBatch
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return false, fmt.Errorf("build search index: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	vals, err := s.ftsSettings(ctx, tx)
	if err != nil {
		return false, err
	}
	if vals[ftsStateKey] != SearchIndexBuilding {
		return true, nil
	}
	built, _ := strconv.ParseInt(vals[ftsBuiltKey], 10, 64)
	target, _ := strconv.ParseInt(vals[ftsTargetKey], 10, 64)
	var hi sql.NullInt64
	if built < target {
		if err := tx.QueryRowContext(ctx, `SELECT MAX(rowid) FROM (
			SELECT rowid FROM audit_events WHERE rowid > ? AND rowid <= ? ORDER BY rowid LIMIT ?)`,
			built, target, batch).Scan(&hi); err != nil {
			return false, fmt.Errorf("build search index: pick range: %w", err)
		}
	}
	if !hi.Valid {
		if err := setFTSProgress(ctx, tx, target, SearchIndexReady); err != nil {
			return false, err
		}
		if err := tx.Commit(); err != nil {
			return false, fmt.Errorf("build search index: %w", err)
		}
		return true, nil
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO audit_events_fts
		(rowid, principal, action, client_host, object_name, database_name, application_name, statement)
		SELECT rowid, principal, action, client_host, object_name, database_name, application_name, statement
		FROM audit_events WHERE rowid > ? AND rowid <= ?`, built, hi.Int64); err != nil {
		return false, fmt.Errorf("build search index: index rows %d-%d: %w", built+1, hi.Int64, err)
	}
	if err := setFTSProgress(ctx, tx, hi.Int64, SearchIndexBuilding); err != nil {
		return false, err
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("build search index: %w", err)
	}
	return false, nil
}

func setFTSProgress(ctx context.Context, tx *sql.Tx, builtUpto int64, state string) error {
	for _, kv := range [][2]string{{ftsBuiltKey, strconv.FormatInt(builtUpto, 10)}, {ftsStateKey, state}} {
		if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
			ON CONFLICT (key) DO UPDATE SET value = excluded.value`, kv[0], kv[1]); err != nil {
			return fmt.Errorf("write %s: %w", kv[0], err)
		}
	}
	return nil
}

// searchMatch returns the FTS5 MATCH expression for q when the index is ready
// and q is made only of words and spaces; "" means use the LIKE search.
func (s *Store) searchMatch(ctx context.Context, q string) string {
	return s.searchMatchCols(ctx, q, ftsSearchColumns)
}

// searchMatchCols is searchMatch restricted to the given FTS column filter.
func (s *Store) searchMatchCols(ctx context.Context, q, cols string) string {
	if !s.ftsAvailable || q == "" {
		return ""
	}
	// Punctuation (dots in names and IPs, wildcards, backslashes) is not
	// tokenized by FTS5; keep the substring semantics for those queries.
	for _, r := range q {
		if !unicode.IsLetter(r) && !unicode.IsNumber(r) && !unicode.IsSpace(r) {
			return ""
		}
	}
	var state string
	// A failed or missing state read means the index cannot be trusted.
	if err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, ftsStateKey).Scan(&state); err != nil || state != SearchIndexReady {
		return ""
	}
	return buildFTSMatchCols(q, cols)
}

// buildFTSMatch turns user input into a MATCH expression that cannot carry FTS
// syntax: the input is split on every rune the unicode61 tokenizer treats as a
// separator, and each remaining word is double-quoted (it holds only letters
// and digits) with a prefix star; words are ANDed. It returns "" when the
// input has no words.
func buildFTSMatch(q string) string { return buildFTSMatchCols(q, ftsSearchColumns) }

func buildFTSMatchCols(q, cols string) string {
	words := strings.FieldsFunc(strings.ToLower(q), func(r rune) bool {
		return !unicode.IsLetter(r) && !unicode.IsNumber(r)
	})
	if len(words) == 0 {
		return ""
	}
	if len(words) > maxFTSTerms {
		words = words[:maxFTSTerms]
	}
	terms := make([]string, len(words))
	for i, w := range words {
		terms[i] = `"` + w + `"*`
	}
	return cols + "(" + strings.Join(terms, " AND ") + ")"
}

// ResetSearchIndex clears the index and schedules a full rebuild: built_upto 0,
// build_target the current highest rowid, state building (ready when the table
// is empty). Use it after a restore or when CheckSearchIndex finds the index
// inconsistent. It is a no-op when the index does not exist in this database.
func (s *Store) ResetSearchIndex(ctx context.Context) error {
	if !s.ftsAvailable {
		return nil
	}
	tx, err := s.db.BeginTx(ctx, nil) // immediate: takes the write lock up front
	if err != nil {
		return fmt.Errorf("reset search index: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	if err := resetSearchIndexTx(ctx, tx); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("reset search index: %w", err)
	}
	return nil
}

func resetSearchIndexTx(ctx context.Context, tx *sql.Tx) error {
	var maxRow int64
	if err := tx.QueryRowContext(ctx, `SELECT COALESCE(MAX(rowid), 0) FROM audit_events`).Scan(&maxRow); err != nil {
		return fmt.Errorf("reset search index: %w", err)
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO audit_events_fts (audit_events_fts) VALUES ('delete-all')`); err != nil {
		return fmt.Errorf("reset search index: clear: %w", err)
	}
	state := SearchIndexBuilding
	if maxRow == 0 {
		state = SearchIndexReady
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, ftsTargetKey, strconv.FormatInt(maxRow, 10)); err != nil {
		return fmt.Errorf("reset search index: %w", err)
	}
	if err := setFTSProgress(ctx, tx, 0, state); err != nil {
		return err
	}
	return nil
}

const ftsCoveredPredicate = `(rowid <= ? OR rowid > ?)`

// checkSampleRows is how many of the lowest and highest covered rowids are
// verified against the index.
const checkSampleRows = 10

// CheckSearchIndex is a cheap consistency check meant for startup: the number
// of indexed documents must equal the number of covered rows, and a sample of
// covered rows (lowest and highest rowids) must be found in the index under
// their own rowid and principal. It reports ok=true when the index is not in
// use (unavailable). A false result means the index should be reset.
func (s *Store) CheckSearchIndex(ctx context.Context) (ok bool, err error) {
	if !s.ftsAvailable {
		return true, nil
	}
	st, err := s.SearchIndexStatus(ctx)
	if err != nil {
		return false, err
	}
	if st.State == SearchIndexUnavailable {
		return true, nil
	}
	built, target := st.BuiltUpto, st.Target
	if st.State == SearchIndexReady {
		built = target // everything up to the target is covered
	}
	var covered, indexed int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events WHERE `+ftsCoveredPredicate, built, target).Scan(&covered); err != nil {
		return false, fmt.Errorf("check search index: %w", err)
	}
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events_fts_docsize`).Scan(&indexed); err != nil {
		return false, fmt.Errorf("check search index: %w", err)
	}
	if covered != indexed {
		return false, nil
	}
	rows, err := s.db.QueryContext(ctx, `SELECT rowid, principal FROM (
			SELECT rowid, principal FROM audit_events WHERE `+ftsCoveredPredicate+` ORDER BY rowid LIMIT ?)
		UNION SELECT rowid, principal FROM (
			SELECT rowid, principal FROM audit_events WHERE `+ftsCoveredPredicate+` ORDER BY rowid DESC LIMIT ?)`,
		built, target, checkSampleRows, built, target, checkSampleRows)
	if err != nil {
		return false, fmt.Errorf("check search index: sample: %w", err)
	}
	type sample struct {
		rowid     int64
		principal string
	}
	var samples []sample
	for rows.Next() {
		var sm sample
		if err := rows.Scan(&sm.rowid, &sm.principal); err != nil {
			_ = rows.Close()
			return false, fmt.Errorf("check search index: sample: %w", err)
		}
		samples = append(samples, sm)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return false, fmt.Errorf("check search index: sample: %w", err)
	}
	_ = rows.Close()
	for _, sm := range samples {
		match := buildFTSMatch(sm.principal)
		if match == "" {
			continue
		}
		var n int
		if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events_fts WHERE audit_events_fts MATCH ? AND rowid = ?`, match, sm.rowid).Scan(&n); err != nil {
			return false, fmt.Errorf("check search index: sample %d: %w", sm.rowid, err)
		}
		if n != 1 {
			return false, nil
		}
	}
	return true, nil
}

// IsBusyError reports whether err is SQLite's busy/locked condition, which is
// transient: callers may retry after a pause.
func IsBusyError(err error) bool {
	if err == nil {
		return false
	}
	msg := err.Error()
	return strings.Contains(msg, "SQLITE_BUSY") || strings.Contains(msg, "SQLITE_LOCKED") || strings.Contains(msg, "database is locked")
}

// ftsTriggerSQL returns the CREATE TRIGGER statements of the FTS migration, so
// they have a single definition.
func ftsTriggerSQL() (string, error) {
	ms, err := loadMigrations()
	if err != nil {
		return "", err
	}
	for _, m := range ms {
		if m.name == ftsMigrationName {
			i := strings.Index(m.sql, "CREATE TRIGGER")
			if i < 0 {
				return "", errors.New("fts migration has no triggers")
			}
			return m.sql[i:], nil
		}
	}
	return "", errors.New("fts migration not found")
}

var ftsTriggerNames = []string{"audit_events_fts_ai", "audit_events_fts_ad", "audit_events_fts_au_del", "audit_events_fts_au_ins"}

// reconcileSearchIndex aligns the FTS triggers with FTS5 availability at Open.
// Without FTS5 the triggers are dropped so inserts never fail with "no such
// module" and the state becomes unavailable. With FTS5, when the state is
// unavailable or the triggers are missing, they are recreated together with a
// reset to building, in one transaction so no insert escapes the index.
func (s *Store) reconcileSearchIndex(ctx context.Context) error {
	var tables int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'audit_events_fts'`).Scan(&tables); err != nil {
		return err
	}
	if tables == 0 {
		return nil // migration not applied (no FTS5 at the time): LIKE search
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	var triggers int
	if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'audit_events_fts_%'`).Scan(&triggers); err != nil {
		return err
	}
	var state string
	_ = tx.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, ftsStateKey).Scan(&state)
	switch {
	case !s.ftsAvailable:
		if triggers == 0 && state == SearchIndexUnavailable {
			return nil
		}
		for _, name := range ftsTriggerNames {
			if _, err := tx.ExecContext(ctx, `DROP TRIGGER IF EXISTS `+name); err != nil {
				return err
			}
		}
		if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
			ON CONFLICT (key) DO UPDATE SET value = excluded.value`, ftsStateKey, SearchIndexUnavailable); err != nil {
			return err
		}
	case triggers == len(ftsTriggerNames) && state != SearchIndexUnavailable:
		return nil
	default:
		trg, err := ftsTriggerSQL()
		if err != nil {
			return err
		}
		for _, name := range ftsTriggerNames {
			if _, err := tx.ExecContext(ctx, `DROP TRIGGER IF EXISTS `+name); err != nil {
				return err
			}
		}
		if _, err := tx.ExecContext(ctx, trg); err != nil {
			return err
		}
		if err := resetSearchIndexTx(ctx, tx); err != nil {
			return err
		}
	}
	return tx.Commit()
}
