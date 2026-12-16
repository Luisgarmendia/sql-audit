package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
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
}

// Store is the embedded database handle.
type Store struct {
	db *sql.DB
}

// Open opens (creating if needed) the SQLite database at path and applies
// pending migrations.
func Open(path string) (*Store, error) {
	db, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(5000)&_pragma=foreign_keys(1)")
	if err != nil {
		return nil, fmt.Errorf("open sqlite %s: %w", path, err)
	}
	if err := migrate(context.Background(), db); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("migrate %s: %w", path, err)
	}
	return &Store{db: db}, nil
}

// Close releases the database.
func (s *Store) Close() error { return s.db.Close() }

// Insert stores one event. It returns ErrDuplicateEvent if the event already exists.
func (s *Store) Insert(ctx context.Context, e Event) error {
	if e.SequenceNo > 1<<63-1 {
		return fmt.Errorf("insert event %s: sequence_no %d out of range", e.ID, e.SequenceNo)
	}
	_, err := s.db.ExecContext(ctx, `INSERT INTO audit_events
		(id, occurred_at, received_at, instance_id, database_name, engine, category, action,
		 principal, client_host, object_name, success, severity, session_id, sequence_no, raw, application_name)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		e.ID, e.OccurredAt.UTC().Format(timeLayout), e.ReceivedAt.UTC().Format(timeLayout),
		e.InstanceID, e.DatabaseName, e.Engine, e.Category, e.Action,
		e.Principal, e.ClientHost, e.ObjectName, e.Success, e.Severity, e.SessionID, int64(e.SequenceNo), e.Raw, e.ApplicationName)
	if err != nil {
		if strings.Contains(err.Error(), "UNIQUE constraint failed") {
			return fmt.Errorf("insert event %s: %w", e.ID, ErrDuplicateEvent)
		}
		return fmt.Errorf("insert event %s: %w", e.ID, err)
	}
	return nil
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
		sequence_no, raw, application_name FROM audit_events `+where+` ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`,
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
			&seq, &e.Raw, &e.ApplicationName); err != nil {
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
