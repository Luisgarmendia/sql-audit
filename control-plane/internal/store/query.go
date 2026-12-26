package store

import (
	"context"
	"database/sql"
	"database/sql/driver"
	"errors"
	"fmt"
	"strings"
	"time"

	"modernc.org/sqlite"
)

// unicodeFoldFunc is a deterministic SQLite scalar function that folds text
// with Go's Unicode-aware strings.ToLower. SQLite's built-in LOWER folds only
// ASCII, which disagrees with Go for names such as "Áreas".
const unicodeFoldFunc = "sql_audit_unicode_lower"

func init() {
	// Registration arguments are constants; failure would only occur on a
	// duplicate name or unsupported arity, so there is nothing to recover here.
	_ = sqlite.RegisterDeterministicScalarFunction(unicodeFoldFunc, 1, unicodeFold)
}

func unicodeFold(_ *sqlite.FunctionContext, args []driver.Value) (driver.Value, error) {
	switch v := args[0].(type) {
	case nil:
		return nil, nil
	case string:
		return strings.ToLower(v), nil
	case []byte:
		return strings.ToLower(string(v)), nil
	default:
		return strings.ToLower(fmt.Sprint(v)), nil
	}
}

func unicodeFoldExpr(column string) string { return unicodeFoldFunc + "(" + column + ")" }

const (
	// DefaultEventLimit is the page size used when a query specifies no limit.
	DefaultEventLimit = 50
	// MaxEventLimit caps the number of events a single query may return.
	MaxEventLimit = 500
)

// ErrEventNotFound is returned when an event with the requested id does not exist.
var ErrEventNotFound = errors.New("event not found")

// EventFilter selects audit events for the read views. Empty string fields and
// zero times apply no filter. Object and Statement are exact case-insensitive
// matches on object_name and statement. Principal and ClientHost are exact
// case-sensitive matches. Label, trimmed, is an exact
// case-insensitive match on either a followed table label or an inventory
// column's native sensitivity_label of the event's schema-qualified table in
// the same instance and database. Limit <= 0 uses DefaultEventLimit; values
// above MaxEventLimit are clamped. Offset must be >= 0.
type EventFilter struct {
	InstanceID   string
	DatabaseName string
	Category     string
	Action       string
	Object       string
	Statement    string
	Principal    string
	ClientHost   string
	Label        string
	From         time.Time
	To           time.Time
	Success      *bool
	Query        string
	// ftsMatch, when set by QueryEvents, replaces the LIKE search of Query
	// with an FTS5 MATCH expression.
	ftsMatch          string
	ftsStatementMatch string
	// StatementQuery matches words of the statement text.
	StatementQuery string
	// IncludeBatches opts the event list into showing BATCH/RPC_COMPLETED rows;
	// they are hidden by default.
	IncludeBatches bool
	// Grouped selects the logical query-group list mode (QueryEventGroups);
	// QueryEvents keeps the flat row contract.
	Grouped bool
	Limit   int
	Offset  int
}

const eventColumns = `id, occurred_at, received_at, instance_id, database_name,
	engine, category, action, principal, client_host, object_name, success, severity, session_id,
	sequence_no, raw, application_name, statement`

type eventScanner interface {
	Scan(dest ...any) error
}

func scanEvent(sc eventScanner) (Event, error) {
	var e Event
	var occ, rec string
	var seq int64
	if err := sc.Scan(&e.ID, &occ, &rec, &e.InstanceID, &e.DatabaseName, &e.Engine, &e.Category,
		&e.Action, &e.Principal, &e.ClientHost, &e.ObjectName, &e.Success, &e.Severity, &e.SessionID,
		&seq, &e.Raw, &e.ApplicationName, &e.Statement); err != nil {
		return Event{}, err
	}
	var err error
	if e.OccurredAt, err = time.Parse(timeLayout, occ); err != nil {
		return Event{}, fmt.Errorf("parse occurred_at of event %s: %w", e.ID, err)
	}
	if e.ReceivedAt, err = time.Parse(timeLayout, rec); err != nil {
		return Event{}, fmt.Errorf("parse received_at of event %s: %w", e.ID, err)
	}
	e.SequenceNo = uint64(seq)
	return e, nil
}

func escapeLike(s string) string {
	var b strings.Builder
	for _, r := range s {
		if r == '\\' || r == '%' || r == '_' {
			b.WriteByte('\\')
		}
		b.WriteRune(r)
	}
	return b.String()
}

// eventConditions builds the WHERE clause shared by event queries and
// overview. scopeOnly limits the filter to instance, database and time range.
func eventConditions(f EventFilter, scopeOnly bool) (string, []any) {
	var conds []string
	var args []any
	addEq := func(column, value string) {
		if value != "" {
			conds = append(conds, column+" = ?")
			args = append(args, value)
		}
	}
	addEq("instance_id", f.InstanceID)
	addEq("database_name", f.DatabaseName)
	if !scopeOnly {
		addEq("category", f.Category)
		addEq("action", f.Action)
		if f.Object != "" {
			conds = append(conds, unicodeFoldExpr("object_name")+" = "+unicodeFoldExpr("?"))
			args = append(args, f.Object)
		}
		if f.Statement != "" {
			conds = append(conds, unicodeFoldExpr("statement")+" = "+unicodeFoldExpr("?"))
			args = append(args, f.Statement)
		}
		addEq("principal", f.Principal)
		addEq("client_host", f.ClientHost)
		if label := strings.TrimSpace(f.Label); label != "" {
			conds = append(conds, `(EXISTS (
				SELECT 1 FROM followed_tables ft
				WHERE ft.instance_id = audit_events.instance_id
					AND ft.database_name = audit_events.database_name
					AND `+unicodeFoldExpr("audit_events.object_name")+` = `+unicodeFoldExpr("ft.schema_name || '.' || ft.table_name")+`
					AND `+unicodeFoldExpr("ft.label")+` = `+unicodeFoldExpr("?")+`
			) OR EXISTS (
				SELECT 1 FROM inventory_columns ic
				WHERE ic.instance_id = audit_events.instance_id
					AND ic.database_name = audit_events.database_name
					AND `+unicodeFoldExpr("audit_events.object_name")+` = `+unicodeFoldExpr("ic.schema_name || '.' || ic.table_name")+`
					AND `+unicodeFoldExpr("ic.sensitivity_label")+` = `+unicodeFoldExpr("?")+`
			))`)
			args = append(args, label, label)
		}
		if f.Success != nil {
			success := 0
			if *f.Success {
				success = 1
			}
			conds = append(conds, "success = ?")
			args = append(args, success)
		}
		if f.ftsStatementMatch != "" {
			conds = append(conds, `audit_events.rowid IN (SELECT rowid FROM audit_events_fts WHERE audit_events_fts MATCH ?)`)
			args = append(args, f.ftsStatementMatch)
		} else if f.StatementQuery != "" {
			conds = append(conds, `LOWER(COALESCE(statement, '')) LIKE ? ESCAPE '\'`)
			args = append(args, "%"+escapeLike(strings.ToLower(f.StatementQuery))+"%")
		}
		if f.ftsMatch != "" {
			conds = append(conds, `audit_events.rowid IN (SELECT rowid FROM audit_events_fts WHERE audit_events_fts MATCH ?)`)
			args = append(args, f.ftsMatch)
		} else if f.Query != "" {
			pattern := "%" + escapeLike(strings.ToLower(f.Query)) + "%"
			conds = append(conds, `(LOWER(principal) LIKE ? ESCAPE '\' OR LOWER(action) LIKE ? ESCAPE '\' OR LOWER(COALESCE(client_host, '')) LIKE ? ESCAPE '\' OR LOWER(COALESCE(object_name, '')) LIKE ? ESCAPE '\' OR LOWER(COALESCE(database_name, '')) LIKE ? ESCAPE '\' OR LOWER(COALESCE(application_name, '')) LIKE ? ESCAPE '\')`)
			args = append(args, pattern, pattern, pattern, pattern, pattern, pattern)
		}
	}
	if !f.From.IsZero() {
		conds = append(conds, "occurred_at >= ?")
		args = append(args, f.From.UTC().Format(timeLayout))
	}
	if !f.To.IsZero() {
		conds = append(conds, "occurred_at < ?")
		args = append(args, f.To.UTC().Format(timeLayout))
	}
	if !f.IncludeBatches {
		conds = append(conds, hiddenActionsCond)
	}
	if len(conds) == 0 {
		return "", args
	}
	return "WHERE " + strings.Join(conds, " AND "), args
}

// QueryEvents returns events matching f, newest first, plus the total number
// of matches ignoring limit and offset.
func (s *Store) QueryEvents(ctx context.Context, f EventFilter) ([]Event, int, error) {
	if f.Offset < 0 {
		return nil, 0, fmt.Errorf("query events: offset must be non-negative, got %d", f.Offset)
	}
	limit := f.Limit
	if limit <= 0 {
		limit = DefaultEventLimit
	}
	if limit > MaxEventLimit {
		limit = MaxEventLimit
	}
	f.ftsMatch = s.searchMatch(ctx, f.Query)
	f.ftsStatementMatch = s.searchMatchCols(ctx, f.StatementQuery, ftsStatementColumns)
	where, args := eventConditions(f, false)
	return s.queryEventPage(ctx, where, args, limit, f.Offset)
}

// EventByID returns the event with the given id, or ErrEventNotFound.
func (s *Store) EventByID(ctx context.Context, id string) (Event, error) {
	e, err := scanEvent(s.db.QueryRowContext(ctx, `SELECT `+eventColumns+` FROM audit_events WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return Event{}, fmt.Errorf("get event %s: %w", id, ErrEventNotFound)
	}
	if err != nil {
		return Event{}, fmt.Errorf("get event %s: %w", id, err)
	}
	return e, nil
}

// Overview returns scoped event totals: count, count per category and the
// latest occurred_at. It runs as one grouped statement so the total and the
// per-category counts are derived from the same snapshot.
func (s *Store) Overview(ctx context.Context, f EventFilter) (count int64, byCategory map[string]int64, lastEventAt *time.Time, err error) {
	where, args := eventConditions(f, true)
	rows, err := s.db.QueryContext(ctx,
		`SELECT category, COUNT(*), MAX(occurred_at) FROM audit_events `+where+` GROUP BY category`, args...)
	if err != nil {
		return 0, nil, nil, fmt.Errorf("overview events: %w", err)
	}
	defer rows.Close()
	byCategory = make(map[string]int64)
	var latest string
	for rows.Next() {
		var category, last string
		var n int64
		if err := rows.Scan(&category, &n, &last); err != nil {
			return 0, nil, nil, fmt.Errorf("scan overview: %w", err)
		}
		byCategory[category] = n
		count += n
		if last > latest {
			latest = last
		}
	}
	if err := rows.Err(); err != nil {
		return 0, nil, nil, fmt.Errorf("iterate overview: %w", err)
	}
	if latest != "" {
		t, err := time.Parse(timeLayout, latest)
		if err != nil {
			return 0, nil, nil, fmt.Errorf("parse overview last_event_at: %w", err)
		}
		t = t.UTC()
		lastEventAt = &t
	}
	return count, byCategory, lastEventAt, nil
}

// Instance is an audited instance and its read-view projection.
type Instance struct {
	ID              string
	Name            string
	Engine          string
	Host            string
	Port            int
	Environment     string
	Categories      string
	EventCount      int64
	LastEventAt     time.Time
	AgentStatus     string
	AgentLastSeenAt time.Time
	RevokedAt       time.Time
}

// ListInstances returns every registered instance with its provisioning
// metadata, event count, last event time and latest agent status, ordered by id.
func (s *Store) ListInstances(ctx context.Context) ([]Instance, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT i.id, i.name, i.engine, i.host, i.port, i.environment,
		i.categories, COALESCE(ev.n, 0), ev.last_at, ag.status, ag.last_seen_at, i.revoked_at
		FROM instances i
		LEFT JOIN (
			SELECT instance_id, COUNT(*) AS n, MAX(occurred_at) AS last_at
			FROM audit_events WHERE `+hiddenActionsCond+` GROUP BY instance_id
		) ev ON ev.instance_id = i.id
		LEFT JOIN agents ag ON ag.id = (
			SELECT a2.id FROM agents a2 WHERE a2.instance_id = i.id
			ORDER BY a2.last_seen_at DESC, a2.id DESC LIMIT 1
		)
		ORDER BY i.id`)
	if err != nil {
		return nil, fmt.Errorf("list instances: %w", err)
	}
	defer rows.Close()
	var out []Instance
	for rows.Next() {
		var i Instance
		var lastEvent, status, lastSeen, revoked sql.NullString
		if err := rows.Scan(&i.ID, &i.Name, &i.Engine, &i.Host, &i.Port, &i.Environment,
			&i.Categories, &i.EventCount, &lastEvent, &status, &lastSeen, &revoked); err != nil {
			return nil, fmt.Errorf("scan instance: %w", err)
		}
		if revoked.Valid {
			if i.RevokedAt, err = time.Parse(timeLayout, revoked.String); err != nil {
				return nil, fmt.Errorf("parse revoked_at of instance %s: %w", i.ID, err)
			}
		}
		if lastEvent.Valid {
			if i.LastEventAt, err = time.Parse(timeLayout, lastEvent.String); err != nil {
				return nil, fmt.Errorf("parse last_event_at of instance %s: %w", i.ID, err)
			}
		}
		if status.Valid {
			i.AgentStatus = status.String
		}
		if lastSeen.Valid {
			if i.AgentLastSeenAt, err = time.Parse(timeLayout, lastSeen.String); err != nil {
				return nil, fmt.Errorf("parse agent_last_seen_at of instance %s: %w", i.ID, err)
			}
		}
		out = append(out, i)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate instances: %w", err)
	}
	return out, nil
}

// Database is a database seen in events, scoped to its instance, with its
// event count and latest event time.
type Database struct {
	InstanceID   string
	DatabaseName string
	EventCount   int64
	LastEventAt  time.Time
}

// ListDatabases returns every non-null database_name present in events, with
// its event count and latest event time, ordered by instance and database.
// An empty instanceID does not filter by instance.
func (s *Store) ListDatabases(ctx context.Context, instanceID string) ([]Database, error) {
	query := `SELECT instance_id, database_name, COUNT(*), MAX(occurred_at)
		FROM audit_events WHERE database_name IS NOT NULL AND ` + hiddenActionsCond
	var args []any
	if instanceID != "" {
		query += ` AND instance_id = ?`
		args = append(args, instanceID)
	}
	query += ` GROUP BY instance_id, database_name ORDER BY instance_id, database_name`
	rows, err := s.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, fmt.Errorf("list databases: %w", err)
	}
	defer rows.Close()
	var out []Database
	for rows.Next() {
		var d Database
		var last string
		if err := rows.Scan(&d.InstanceID, &d.DatabaseName, &d.EventCount, &last); err != nil {
			return nil, fmt.Errorf("scan database: %w", err)
		}
		if d.LastEventAt, err = time.Parse(timeLayout, last); err != nil {
			return nil, fmt.Errorf("parse last_event_at of database %s/%s: %w", d.InstanceID, d.DatabaseName, err)
		}
		out = append(out, d)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate databases: %w", err)
	}
	return out, nil
}

// ListAgents returns every registered agent, ordered by id.
func (s *Store) ListAgents(ctx context.Context) ([]Agent, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT a.id, a.instance_id, a.version, a.status, a.last_seen_at, i.revoked_at, a.update_target
		FROM agents a LEFT JOIN instances i ON i.id = a.instance_id ORDER BY a.id`)
	if err != nil {
		return nil, fmt.Errorf("list agents: %w", err)
	}
	defer rows.Close()
	var out []Agent
	for rows.Next() {
		var a Agent
		var seen, revoked sql.NullString
		if err := rows.Scan(&a.ID, &a.InstanceID, &a.Version, &a.Status, &seen, &revoked, &a.UpdateTarget); err != nil {
			return nil, fmt.Errorf("scan agent: %w", err)
		}
		if revoked.Valid {
			if a.RevokedAt, err = time.Parse(timeLayout, revoked.String); err != nil {
				return nil, fmt.Errorf("parse revoked_at of agent %s: %w", a.ID, err)
			}
		}
		if seen.Valid {
			if a.LastSeenAt, err = time.Parse(timeLayout, seen.String); err != nil {
				return nil, fmt.Errorf("parse last_seen_at of agent %s: %w", a.ID, err)
			}
		}
		out = append(out, a)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate agents: %w", err)
	}
	return out, nil
}

// EventStats returns the total number of stored events and the count per
// category present in the store.
func (s *Store) EventStats(ctx context.Context) (int64, map[string]int64, error) {
	total, byCategory, _, err := s.Overview(ctx, EventFilter{})
	if err != nil {
		return 0, nil, err
	}
	return total, byCategory, nil
}
