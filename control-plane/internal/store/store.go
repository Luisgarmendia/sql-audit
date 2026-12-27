package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"os"
	"strings"
	"time"

	_ "modernc.org/sqlite" // pure Go, cgo-free driver (A4)
)

// timeLayout is fixed-width RFC 3339 UTC so TEXT timestamps sort chronologically.
const timeLayout = "2006-01-02T15:04:05.000000000Z"

// ErrDuplicateEvent is returned when an event with the same instance_id and
// sequence_no (or the same id) is already stored.
var ErrDuplicateEvent = errors.New("duplicate audit event")

// Event is the canonical audit event (see proto/audit/v1/audit.proto).
type Event struct {
	ID           string
	OccurredAt   time.Time
	ReceivedAt   time.Time
	InstanceID   string
	DatabaseName *string // nil = server level
	Engine       string
	Category     string
	Action       string
	Principal    string
	ClientHost   *string
	ObjectName   *string
	Success      bool
	Severity     string
	SessionID    string
	SequenceNo   uint64
	Raw          string
	// ApplicationName is the client application; nil when unknown.
	ApplicationName *string
	// Statement is the engine statement text, already truncated by the agent
	// (at most 4096 UTF-8 bytes plus a marker); nil when the engine gave none.
	Statement *string
	// Recovered marks an event emitted by the agent's safe recovery pass;
	// persisted in audit_events.recovered and excluded from alarm evaluation.
	Recovered bool
}

// Store is the embedded database handle.
type Store struct {
	db *sql.DB
	// ftsAvailable is true when the FTS5 index migration is applied.
	ftsAvailable bool
}

const insertEventSQL = `INSERT INTO audit_events
		(id, occurred_at, received_at, instance_id, database_name, engine, category, action,
		 principal, client_host, object_name, success, severity, session_id, sequence_no, raw, application_name, statement)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`

// insertEventWithSourceSQL stores the canonical source key and recovered flag
// added by migration 0046. insertEventSQL stays as the pre-0046 column list
// used by schema-migration tests.
const insertEventWithSourceSQL = `INSERT INTO audit_events
		(id, occurred_at, received_at, instance_id, database_name, engine, category, action,
		 principal, client_host, object_name, success, severity, session_id, sequence_no, raw, application_name, statement,
		 recovered, source_key)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`

func eventInsertArgs(e Event) []any {
	return []any{
		e.ID, e.OccurredAt.UTC().Format(timeLayout), e.ReceivedAt.UTC().Format(timeLayout),
		e.InstanceID, e.DatabaseName, e.Engine, e.Category, e.Action,
		e.Principal, e.ClientHost, e.ObjectName, e.Success, e.Severity, e.SessionID,
		int64(e.SequenceNo), e.Raw, e.ApplicationName, e.Statement,
	}
}

// restrictSQLiteFile sets mode 0600 on a SQLite database file, ignoring a
// missing WAL or SHM companion.
func restrictSQLiteFile(path string) error {
	if err := os.Chmod(path, 0o600); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return nil
}

func restrictSQLiteFiles(path string) error {
	for _, p := range []string{path, path + "-wal", path + "-shm"} {
		if err := restrictSQLiteFile(p); err != nil {
			return fmt.Errorf("chmod %s: %w", p, err)
		}
	}
	return nil
}

// ensurePrivateSQLiteFile creates the database file 0600 when missing and
// tightens an existing file before SQLite can write to it.
func ensurePrivateSQLiteFile(path string) error {
	f, err := os.OpenFile(path, os.O_RDWR|os.O_CREATE, 0o600)
	if err != nil {
		return fmt.Errorf("create database file: %w", err)
	}
	if err := f.Close(); err != nil {
		return fmt.Errorf("close database file: %w", err)
	}
	return restrictSQLiteFile(path)
}

// Open opens (creating if needed) the SQLite database at path and applies
// pending migrations.
func Open(path string) (*Store, error) {
	if err := ensurePrivateSQLiteFile(path); err != nil {
		return nil, fmt.Errorf("open sqlite %s: %w", path, err)
	}
	dsn := path + "?_pragma=busy_timeout(15000)&_pragma=journal_mode(WAL)&_pragma=synchronous(NORMAL)&_pragma=foreign_keys(1)&_txlock=immediate"
	db, err := sql.Open("sqlite", dsn)
	if err != nil {
		return nil, fmt.Errorf("open sqlite %s: %w", path, err)
	}
	if err := migrate(context.Background(), db); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("migrate %s: %w", path, err)
	}
	if err := restrictSQLiteFiles(path); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("secure sqlite %s: %w", path, err)
	}
	s := &Store{db: db, ftsAvailable: ftsProbe() == nil}
	if err := s.reconcileSearchIndex(context.Background()); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("search index %s: %w", path, err)
	}
	return s, nil
}

// OpenExisting opens the database at path like Open but never creates it: it
// fails when the file does not exist.
func OpenExisting(path string) (*Store, error) {
	if _, err := os.Stat(path); err != nil {
		return nil, fmt.Errorf("database %s: %w", path, err)
	}
	return Open(path)
}

// Close checkpoints the WAL and releases the database.
func (s *Store) Close() error {
	if _, err := s.db.ExecContext(context.Background(), `PRAGMA wal_checkpoint(TRUNCATE)`); err != nil {
		_ = s.db.Close()
		return fmt.Errorf("checkpoint sqlite: %w", err)
	}
	return s.db.Close()
}

// Insert stores one event. It returns ErrDuplicateEvent if the event already exists.
func (s *Store) Insert(ctx context.Context, e Event) error {
	if e.SequenceNo > 1<<63-1 {
		return fmt.Errorf("insert event %s: sequence_no %d out of range", e.ID, e.SequenceNo)
	}
	key := eventSourceKey(e)
	if e.Recovered {
		return s.insertRecovered(ctx, e, key)
	}
	_, err := s.db.ExecContext(ctx, insertEventWithSourceSQL, append(eventInsertArgs(e), false, key)...)
	if err != nil {
		if strings.Contains(err.Error(), "UNIQUE constraint failed") {
			return fmt.Errorf("insert event %s: %w", e.ID, ErrDuplicateEvent)
		}
		return fmt.Errorf("insert event %s: %w", e.ID, err)
	}
	return nil
}

// insertRecovered stores one recovered event unless its source key is already
// present for the instance.
func (s *Store) insertRecovered(ctx context.Context, e Event, key string) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("insert event %s: %w", e.ID, err)
	}
	defer func() { _ = tx.Rollback() }()
	var n int
	if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events WHERE instance_id = ? AND source_key = ?`,
		e.InstanceID, key).Scan(&n); err != nil {
		return fmt.Errorf("insert event %s: %w", e.ID, err)
	}
	if n > 0 {
		return fmt.Errorf("insert event %s: %w", e.ID, ErrDuplicateEvent)
	}
	if _, err := tx.ExecContext(ctx, insertEventWithSourceSQL, append(eventInsertArgs(e), true, key)...); err != nil {
		if strings.Contains(err.Error(), "UNIQUE constraint failed") {
			return fmt.Errorf("insert event %s: %w", e.ID, ErrDuplicateEvent)
		}
		return fmt.Errorf("insert event %s: %w", e.ID, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("insert event %s: %w", e.ID, err)
	}
	return nil
}

const sourceKeyLookupChunk = 400

type sourceKeyRef struct {
	instanceID string
	sourceKey  string
}

// existingSourceCounts returns how many stored rows already exist for each
// recovered event's (instance_id, source_key), queried in chunks below
// SQLite's bind variable limit.
func existingSourceCounts(ctx context.Context, tx *sql.Tx, events []Event, keys []string) (map[sourceKeyRef]int, error) {
	groups := map[string]map[string]struct{}{}
	for i, e := range events {
		if !e.Recovered || e.SequenceNo > 1<<63-1 {
			continue
		}
		set := groups[e.InstanceID]
		if set == nil {
			set = map[string]struct{}{}
			groups[e.InstanceID] = set
		}
		set[keys[i]] = struct{}{}
	}
	counts := map[sourceKeyRef]int{}
	for instanceID, set := range groups {
		unique := make([]string, 0, len(set))
		for key := range set {
			unique = append(unique, key)
		}
		for start := 0; start < len(unique); start += sourceKeyLookupChunk {
			end := min(start+sourceKeyLookupChunk, len(unique))
			chunk := unique[start:end]
			args := make([]any, 0, len(chunk)+1)
			args = append(args, instanceID)
			for _, key := range chunk {
				args = append(args, key)
			}
			placeholders := "?" + strings.Repeat(", ?", len(chunk)-1)
			rows, err := tx.QueryContext(ctx,
				`SELECT source_key, COUNT(*) FROM audit_events WHERE instance_id = ? AND source_key IN (`+placeholders+`) GROUP BY source_key`,
				args...)
			if err != nil {
				return nil, err
			}
			for rows.Next() {
				var key string
				var n int
				if err := rows.Scan(&key, &n); err != nil {
					_ = rows.Close()
					return nil, err
				}
				counts[sourceKeyRef{instanceID, key}] = n
			}
			if err := rows.Err(); err != nil {
				_ = rows.Close()
				return nil, err
			}
			_ = rows.Close()
		}
	}
	return counts, nil
}

// InsertBatch stores events in one transaction. accepted counts newly stored
// events, duplicates counts events skipped because their id or
// (instance_id, sequence_no) already existed (including earlier rows in the
// same batch) or because a recovered event's (instance_id, source_key)
// occurrence was already stored, and rejected counts events whose
// sequence_no is out of range. Duplicates and rejected rows do not abort the
// batch.
func (s *Store) InsertBatch(ctx context.Context, events []Event) (accepted, duplicates, rejected int, err error) {
	if len(events) == 0 {
		return 0, 0, 0, nil
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, 0, 0, fmt.Errorf("insert event batch: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	keys := make([]string, len(events))
	for i := range events {
		keys[i] = eventSourceKey(events[i])
	}
	counts, err := existingSourceCounts(ctx, tx, events, keys)
	if err != nil {
		return 0, 0, 0, fmt.Errorf("insert event batch: %w", err)
	}
	stmt, err := tx.PrepareContext(ctx, insertEventWithSourceSQL+` ON CONFLICT DO NOTHING`)
	if err != nil {
		return 0, 0, 0, fmt.Errorf("prepare insert event batch: %w", err)
	}
	defer stmt.Close()
	for i, e := range events {
		if e.SequenceNo > 1<<63-1 {
			rejected++
			continue
		}
		key := keys[i]
		ref := sourceKeyRef{e.InstanceID, key}
		if e.Recovered {
			if counts[ref] > 0 {
				counts[ref]--
				duplicates++
				continue
			}
			res, err := stmt.ExecContext(ctx, append(eventInsertArgs(e), true, key)...)
			if err != nil {
				return 0, 0, 0, fmt.Errorf("insert event %s: %w", e.ID, err)
			}
			n, err := res.RowsAffected()
			if err != nil {
				return 0, 0, 0, fmt.Errorf("insert event %s: %w", e.ID, err)
			}
			if n == 0 {
				duplicates++
				continue
			}
			accepted++
			continue
		}
		res, err := stmt.ExecContext(ctx, append(eventInsertArgs(e), false, key)...)
		if err != nil {
			return 0, 0, 0, fmt.Errorf("insert event %s: %w", e.ID, err)
		}
		n, err := res.RowsAffected()
		if err != nil {
			return 0, 0, 0, fmt.Errorf("insert event %s: %w", e.ID, err)
		}
		if n == 0 {
			duplicates++
			continue
		}
		accepted++
		// A normal insert in this batch is existing storage for a recovered
		// occurrence of the same source later in the batch.
		counts[ref]++
	}
	if err := tx.Commit(); err != nil {
		return 0, 0, 0, fmt.Errorf("commit event batch: %w", err)
	}
	return accepted, duplicates, rejected, nil
}

// QueryByInstance returns up to limit events of an instance, newest first.
func (s *Store) QueryByInstance(ctx context.Context, instanceID string, limit int) ([]Event, error) {
	return s.query(ctx, limit, `WHERE instance_id = ?`, instanceID)
}

// QueryByInstanceDatabase returns up to limit events of one database of an instance, newest first.
func (s *Store) QueryByInstanceDatabase(ctx context.Context, instanceID, database string, limit int) ([]Event, error) {
	return s.query(ctx, limit, `WHERE instance_id = ? AND database_name = ?`, instanceID, database)
}

func (s *Store) query(ctx context.Context, limit int, where string, args ...any) ([]Event, error) {
	if limit <= 0 {
		return nil, fmt.Errorf("query events: limit must be positive, got %d", limit)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT id, occurred_at, received_at, instance_id, database_name,
		engine, category, action, principal, client_host, object_name, success, severity, session_id,
		sequence_no, raw, application_name, statement FROM audit_events `+where+` ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`,
		append(args, limit)...)
	if err != nil {
		return nil, fmt.Errorf("query events: %w", err)
	}
	defer rows.Close()
	var out []Event
	for rows.Next() {
		var e Event
		var occ, rec string
		var seq int64
		if err := rows.Scan(&e.ID, &occ, &rec, &e.InstanceID, &e.DatabaseName, &e.Engine, &e.Category,
			&e.Action, &e.Principal, &e.ClientHost, &e.ObjectName, &e.Success, &e.Severity, &e.SessionID,
			&seq, &e.Raw, &e.ApplicationName, &e.Statement); err != nil {
			return nil, fmt.Errorf("scan event: %w", err)
		}
		if e.OccurredAt, err = time.Parse(timeLayout, occ); err != nil {
			return nil, fmt.Errorf("parse occurred_at of event %s: %w", e.ID, err)
		}
		if e.ReceivedAt, err = time.Parse(timeLayout, rec); err != nil {
			return nil, fmt.Errorf("parse received_at of event %s: %w", e.ID, err)
		}
		e.SequenceNo = uint64(seq)
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate events: %w", err)
	}
	return out, nil
}
