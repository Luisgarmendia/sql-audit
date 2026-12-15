package store

import (
	"context"
	"database/sql"
	"fmt"
	"strings"
	"time"
)

const (
	// DefaultEventLimit is the page size used when a query specifies no limit.
	DefaultEventLimit = 100
	// MaxEventLimit caps the number of events a single query may return.
	MaxEventLimit = 500
)

// EventFilter selects audit events for the read views. Empty string fields
// apply no filter. Limit <= 0 uses DefaultEventLimit; values above
// MaxEventLimit are clamped.
type EventFilter struct {
	InstanceID   string
	DatabaseName string
	Category     string
	Action       string
	Limit        int
}

// QueryEvents returns events matching f, newest first.
func (s *Store) QueryEvents(ctx context.Context, f EventFilter) ([]Event, error) {
	limit := f.Limit
	if limit <= 0 {
		limit = DefaultEventLimit
	}
	if limit > MaxEventLimit {
		limit = MaxEventLimit
	}
	var conds []string
	var args []any
	add := func(column, value string) {
		if value != "" {
			conds = append(conds, column+" = ?")
			args = append(args, value)
		}
	}
	add("instance_id", f.InstanceID)
	add("database_name", f.DatabaseName)
	add("category", f.Category)
	add("action", f.Action)
	where := ""
	if len(conds) > 0 {
		where = "WHERE " + strings.Join(conds, " AND ")
	}
	return s.query(ctx, limit, where, args...)
}

// Instance is an audited instance and the number of events stored for it.
type Instance struct {
	ID         string
	Name       string
	Engine     string
	Host       string
	EventCount int64
}

// ListInstances returns every registered instance with its event count,
// ordered by id.
func (s *Store) ListInstances(ctx context.Context) ([]Instance, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT i.id, i.name, i.engine, i.host, COALESCE(ev.n, 0)
		FROM instances i
		LEFT JOIN (
			SELECT instance_id, COUNT(*) AS n FROM audit_events GROUP BY instance_id
		) ev ON ev.instance_id = i.id
		ORDER BY i.id`)
	if err != nil {
		return nil, fmt.Errorf("list instances: %w", err)
	}
	defer rows.Close()
	var out []Instance
	for rows.Next() {
		var i Instance
		if err := rows.Scan(&i.ID, &i.Name, &i.Engine, &i.Host, &i.EventCount); err != nil {
			return nil, fmt.Errorf("scan instance: %w", err)
		}
		out = append(out, i)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate instances: %w", err)
	}
	return out, nil
}

// Database is a database seen in events, scoped to its instance, with its
// event count.
type Database struct {
	InstanceID   string
	DatabaseName string
	EventCount   int64
}

// ListDatabases returns every non-null database_name present in events with
// its event count, ordered by instance and database.
func (s *Store) ListDatabases(ctx context.Context) ([]Database, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, database_name, COUNT(*)
		FROM audit_events WHERE database_name IS NOT NULL
		GROUP BY instance_id, database_name
		ORDER BY instance_id, database_name`)
	if err != nil {
		return nil, fmt.Errorf("list databases: %w", err)
	}
	defer rows.Close()
	var out []Database
	for rows.Next() {
		var d Database
		if err := rows.Scan(&d.InstanceID, &d.DatabaseName, &d.EventCount); err != nil {
			return nil, fmt.Errorf("scan database: %w", err)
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
	rows, err := s.db.QueryContext(ctx, `SELECT id, instance_id, version, status, last_seen_at
		FROM agents ORDER BY id`)
	if err != nil {
		return nil, fmt.Errorf("list agents: %w", err)
	}
	defer rows.Close()
	var out []Agent
	for rows.Next() {
		var a Agent
		var seen sql.NullString
		if err := rows.Scan(&a.ID, &a.InstanceID, &a.Version, &a.Status, &seen); err != nil {
			return nil, fmt.Errorf("scan agent: %w", err)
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
	var total int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events`).Scan(&total); err != nil {
		return 0, nil, fmt.Errorf("count events: %w", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT category, COUNT(*) FROM audit_events GROUP BY category`)
	if err != nil {
		return 0, nil, fmt.Errorf("count events by category: %w", err)
	}
	defer rows.Close()
	byCategory := make(map[string]int64)
	for rows.Next() {
		var category string
		var count int64
		if err := rows.Scan(&category, &count); err != nil {
			return 0, nil, fmt.Errorf("scan event category count: %w", err)
		}
		byCategory[category] = count
	}
	if err := rows.Err(); err != nil {
		return 0, nil, fmt.Errorf("iterate event category counts: %w", err)
	}
	return total, byCategory, nil
}
