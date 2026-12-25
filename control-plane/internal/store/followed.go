package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"
)

// ErrFollowedTableNotFound is returned when deleting a followed table that is
// not stored.
var ErrFollowedTableNotFound = errors.New("followed table not found")

// ErrInvalidFollowedAction is returned when a followed table action is empty
// or not one of SELECT, INSERT, UPDATE or DELETE.
var ErrInvalidFollowedAction = errors.New("invalid action")

// ErrInvalidFollowedObjectType is returned for a followed object kind other
// than table or procedure.
var ErrInvalidFollowedObjectType = errors.New("invalid object type")

// Followed object kinds stored in followed_tables.object_type.
const (
	FollowedObjectTable     = "table"
	FollowedObjectProcedure = "procedure"
)

var followedActions = map[string]bool{
	"SELECT": true,
	"INSERT": true,
	"UPDATE": true,
	"DELETE": true,
}

// Followed table coverage statuses.
const (
	FollowedStatusPending = "pending"
	FollowedStatusCovered = "covered"
)

// TableSummaryRange24h is the default range of GET /api/followed-tables/summary.
const TableSummaryRange24h = "24h"

// ErrInvalidTableSummaryRange is returned for a table summary range other than
// 1h, 24h, 7d, 30d or all.
var ErrInvalidTableSummaryRange = errors.New("invalid table summary range")

// ValidTableSummaryRange reports whether rng is accepted by TableSummary.
func ValidTableSummaryRange(rng string) bool {
	if rng == "all" {
		return true
	}
	_, ok := alarmPreviewRanges[rng]
	return ok
}

// TableActionCount is the number of matching events for one action.
type TableActionCount struct {
	Action string
	Count  int64
}

// TablePrincipalCount is the number of matching events for one principal.
type TablePrincipalCount struct {
	Principal string
	Count     int64
}

// TableEventSummary aggregates one table's events over a time range.
type TableEventSummary struct {
	Range       string
	Events      int64
	LastEventAt time.Time
	ByAction    []TableActionCount
	ByPrincipal []TablePrincipalCount
}

// FollowedTable is one object (table or procedure) followed for audit in a
// database. ObjectType is FollowedObjectTable or FollowedObjectProcedure and
// TableName holds the object name in both cases. Status, LastEventAt and
// EventsSinceFollowed describe coverage: matching events at or after CreatedAt
// (the followed_at time).
type FollowedTable struct {
	InstanceID          string
	DatabaseName        string
	SchemaName          string
	TableName           string
	ObjectType          string
	Actions             []string
	Label               string
	CreatedAt           time.Time
	UpdatedAt           time.Time
	Status              string
	LastEventAt         time.Time
	EventsSinceFollowed int64
}

// NormalizeFollowedActions deduplicates, uppercases and sorts actions. It
// returns ErrInvalidFollowedAction for an empty list or any action outside
// SELECT, INSERT, UPDATE and DELETE.
func NormalizeFollowedActions(actions []string) ([]string, error) {
	if len(actions) == 0 {
		return nil, ErrInvalidFollowedAction
	}
	seen := make(map[string]bool, len(actions))
	out := make([]string, 0, len(actions))
	for _, action := range actions {
		action = strings.ToUpper(strings.TrimSpace(action))
		if !followedActions[action] {
			return nil, ErrInvalidFollowedAction
		}
		if !seen[action] {
			seen[action] = true
			out = append(out, action)
		}
	}
	sort.Strings(out)
	return out, nil
}

// UpsertFollowedTable inserts or updates a followed object by its four-name
// key. ObjectType defaults to table; unknown kinds return
// ErrInvalidFollowedObjectType. Actions are optional: an empty list keeps the
// stored actions on update and leaves the column empty on insert, since
// following is only a bookmark over the general audit. CreatedAt is set on
// insert and preserved by later upserts; UpdatedAt defaults to now when zero.
func (s *Store) UpsertFollowedTable(ctx context.Context, ft FollowedTable) (FollowedTable, error) {
	if ft.InstanceID == "" || ft.DatabaseName == "" || ft.SchemaName == "" || ft.TableName == "" {
		return FollowedTable{}, fmt.Errorf("upsert followed table: instance, database, schema and table are required")
	}
	objectType := ft.ObjectType
	if objectType == "" {
		objectType = FollowedObjectTable
	}
	if objectType != FollowedObjectTable && objectType != FollowedObjectProcedure {
		return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, ErrInvalidFollowedObjectType)
	}
	actions := make([]string, 0, len(ft.Actions))
	if len(ft.Actions) > 0 {
		var err error
		actions, err = NormalizeFollowedActions(ft.Actions)
		if err != nil {
			return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
				ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
		}
	}
	now := time.Now().UTC()
	created := ft.CreatedAt
	if created.IsZero() {
		created = now
	}
	updated := ft.UpdatedAt
	if updated.IsZero() {
		updated = now
	}
	createdTS := created.UTC().Format(timeLayout)
	updatedTS := updated.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `INSERT INTO followed_tables
		(instance_id, database_name, schema_name, table_name, object_type, actions, label, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (instance_id, database_name, schema_name, table_name) DO UPDATE SET
			object_type = excluded.object_type,
			actions = CASE WHEN excluded.actions <> '' THEN excluded.actions ELSE followed_tables.actions END,
			label = excluded.label,
			updated_at = excluded.updated_at`,
		ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, objectType,
		strings.Join(actions, ","), ft.Label, createdTS, updatedTS); err != nil {
		return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	stored, err := scanFollowedTableCoverage(tx.QueryRowContext(ctx, followedTableCoverageSelect+`
		WHERE ft.instance_id = ? AND ft.database_name = ? AND ft.schema_name = ? AND ft.table_name = ?`+
		followedTableCoverageGroup, ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName))
	if err != nil {
		return FollowedTable{}, fmt.Errorf("read followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	if err := tx.Commit(); err != nil {
		return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	return stored, nil
}

// DeleteFollowedTable removes a followed table by its four-name key. It
// returns ErrFollowedTableNotFound when no row matches.
func (s *Store) DeleteFollowedTable(ctx context.Context, instanceID, databaseName, schemaName, tableName string) error {
	res, err := s.db.ExecContext(ctx, `DELETE FROM followed_tables
		WHERE instance_id = ? AND database_name = ? AND schema_name = ? AND table_name = ?`,
		instanceID, databaseName, schemaName, tableName)
	if err != nil {
		return fmt.Errorf("delete followed table %s/%s/%s.%s: %w", instanceID, databaseName, schemaName, tableName, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("delete followed table %s/%s/%s.%s: %w", instanceID, databaseName, schemaName, tableName, err)
	}
	if n == 0 {
		return fmt.Errorf("delete followed table %s/%s/%s.%s: %w", instanceID, databaseName, schemaName, tableName, ErrFollowedTableNotFound)
	}
	return nil
}

// followedTableCoverageSelect joins each followed table with its matching
// audit events for coverage. The agent promotes schema_name and object_name
// into object_name as schema.table (agent/crates/agent-core/src/sqlserver_map.rs),
// so coverage matches Unicode case-insensitively on schema_name || '.' ||
// table_name and counts events with occurred_at >= followed_at (the row's
// created_at). Aggregating in one grouped query avoids an N+1 query per
// followed table.
const followedTableCoverageSelect = `SELECT ft.instance_id, ft.database_name, ft.schema_name, ft.table_name,
	ft.object_type, ft.actions, ft.label, ft.created_at, ft.updated_at,
	COUNT(ev.id), MAX(ev.occurred_at)
	FROM followed_tables ft
	LEFT JOIN audit_events ev ON ev.instance_id = ft.instance_id
		AND ev.database_name = ft.database_name
		AND ev.occurred_at >= ft.created_at
		AND ` + unicodeFoldFunc + `(ev.object_name) = ` + unicodeFoldFunc + `(ft.schema_name || '.' || ft.table_name)`

const followedTableCoverageGroup = ` GROUP BY ft.instance_id, ft.database_name, ft.schema_name, ft.table_name,
	ft.object_type, ft.actions, ft.label, ft.created_at, ft.updated_at`

func scanFollowedTableCoverage(sc eventScanner) (FollowedTable, error) {
	var ft FollowedTable
	var actions, created, updated string
	var last sql.NullString
	if err := sc.Scan(&ft.InstanceID, &ft.DatabaseName, &ft.SchemaName, &ft.TableName,
		&ft.ObjectType, &actions, &ft.Label, &created, &updated, &ft.EventsSinceFollowed, &last); err != nil {
		return FollowedTable{}, err
	}
	ft.Actions = make([]string, 0)
	for _, action := range strings.Split(actions, ",") {
		if action != "" {
			ft.Actions = append(ft.Actions, action)
		}
	}
	var err error
	if ft.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return FollowedTable{}, fmt.Errorf("parse created_at of followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	if ft.UpdatedAt, err = time.Parse(timeLayout, updated); err != nil {
		return FollowedTable{}, fmt.Errorf("parse updated_at of followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	ft.Status = FollowedStatusPending
	if last.Valid && last.String != "" {
		t, err := time.Parse(timeLayout, last.String)
		if err != nil {
			return FollowedTable{}, fmt.Errorf("parse last_event_at of followed table %s/%s/%s.%s: %w",
				ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
		}
		ft.Status = FollowedStatusCovered
		ft.LastEventAt = t.UTC()
	}
	return ft, nil
}

// ListFollowedTables returns every followed table ordered by instance,
// database, schema and table, with its coverage since followed_at.
func (s *Store) ListFollowedTables(ctx context.Context) ([]FollowedTable, error) {
	rows, err := s.db.QueryContext(ctx, followedTableCoverageSelect+followedTableCoverageGroup+`
		ORDER BY ft.instance_id, ft.database_name, ft.schema_name, ft.table_name`)
	if err != nil {
		return nil, fmt.Errorf("list followed tables: %w", err)
	}
	defer rows.Close()
	var out []FollowedTable
	for rows.Next() {
		ft, err := scanFollowedTableCoverage(rows)
		if err != nil {
			return nil, fmt.Errorf("scan followed table: %w", err)
		}
		out = append(out, ft)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate followed tables: %w", err)
	}
	return out, nil
}

// ListFollowedTablesForDatabase returns the followed tables of one database of
// an instance ordered by schema and table, with their coverage since
// followed_at.
func (s *Store) ListFollowedTablesForDatabase(ctx context.Context, instanceID, databaseName string) ([]FollowedTable, error) {
	rows, err := s.db.QueryContext(ctx, followedTableCoverageSelect+`
		WHERE ft.instance_id = ? AND ft.database_name = ?`+followedTableCoverageGroup+`
		ORDER BY ft.schema_name, ft.table_name`, instanceID, databaseName)
	if err != nil {
		return nil, fmt.Errorf("list followed tables %s/%s: %w", instanceID, databaseName, err)
	}
	defer rows.Close()
	var out []FollowedTable
	for rows.Next() {
		ft, err := scanFollowedTableCoverage(rows)
		if err != nil {
			return nil, fmt.Errorf("scan followed table: %w", err)
		}
		out = append(out, ft)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate followed tables %s/%s: %w", instanceID, databaseName, err)
	}
	return out, nil
}

// TableSummary returns event totals, the latest occurred_at, per-action counts
// and the top 10 principal counts for one table within a range. An empty range
// defaults to 24h; fixed ranges cover occurred_at in [now-span, now] and all
// has no time bounds. Matching uses the same exact case-insensitive
// schema.table object_name rule as followed-table coverage.
func (s *Store) TableSummary(ctx context.Context, instanceID, databaseName, schemaName, tableName, rng string, now time.Time) (TableEventSummary, error) {
	if instanceID == "" || databaseName == "" || schemaName == "" || tableName == "" {
		return TableEventSummary{}, fmt.Errorf("table summary: instance, database, schema and table are required")
	}
	if rng == "" {
		rng = TableSummaryRange24h
	}
	if !ValidTableSummaryRange(rng) {
		return TableEventSummary{}, fmt.Errorf("table summary range %q: %w", rng, ErrInvalidTableSummaryRange)
	}
	filter := EventFilter{
		InstanceID: instanceID, DatabaseName: databaseName,
		Object: schemaName + "." + tableName,
	}
	if rng != "all" {
		span, _ := alarmPreviewRanges[rng]
		filter.From = now.UTC().Add(-span)
		// To is exclusive; one nanosecond past now includes an event at now.
		filter.To = now.UTC().Add(time.Nanosecond)
	}
	where, args := eventConditions(filter, false)
	out := TableEventSummary{
		Range:       rng,
		ByAction:    make([]TableActionCount, 0),
		ByPrincipal: make([]TablePrincipalCount, 0),
	}
	var last sql.NullString
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*), MAX(occurred_at) FROM audit_events `+where, args...).
		Scan(&out.Events, &last); err != nil {
		return TableEventSummary{}, fmt.Errorf("summarize table %s/%s/%s.%s: %w",
			instanceID, databaseName, schemaName, tableName, err)
	}
	if last.Valid && last.String != "" {
		t, err := time.Parse(timeLayout, last.String)
		if err != nil {
			return TableEventSummary{}, fmt.Errorf("parse table summary last_event_at %s/%s/%s.%s: %w",
				instanceID, databaseName, schemaName, tableName, err)
		}
		out.LastEventAt = t.UTC()
	}
	actionRows, err := s.db.QueryContext(ctx, `SELECT action, COUNT(*) FROM audit_events `+where+
		` GROUP BY action ORDER BY COUNT(*) DESC, action ASC`, args...)
	if err != nil {
		return TableEventSummary{}, fmt.Errorf("summarize table actions %s/%s/%s.%s: %w",
			instanceID, databaseName, schemaName, tableName, err)
	}
	defer actionRows.Close()
	for actionRows.Next() {
		var a TableActionCount
		if err := actionRows.Scan(&a.Action, &a.Count); err != nil {
			return TableEventSummary{}, fmt.Errorf("scan table summary action: %w", err)
		}
		out.ByAction = append(out.ByAction, a)
	}
	if err := actionRows.Err(); err != nil {
		return TableEventSummary{}, fmt.Errorf("iterate table summary actions: %w", err)
	}
	if err := actionRows.Close(); err != nil {
		return TableEventSummary{}, fmt.Errorf("close table summary actions: %w", err)
	}
	principalArgs := append(append([]any{}, args...), 10)
	principalRows, err := s.db.QueryContext(ctx, `SELECT principal, COUNT(*) FROM audit_events `+where+
		` GROUP BY principal ORDER BY COUNT(*) DESC, principal ASC LIMIT ?`, principalArgs...)
	if err != nil {
		return TableEventSummary{}, fmt.Errorf("summarize table principals %s/%s/%s.%s: %w",
			instanceID, databaseName, schemaName, tableName, err)
	}
	defer principalRows.Close()
	for principalRows.Next() {
		var p TablePrincipalCount
		if err := principalRows.Scan(&p.Principal, &p.Count); err != nil {
			return TableEventSummary{}, fmt.Errorf("scan table summary principal: %w", err)
		}
		out.ByPrincipal = append(out.ByPrincipal, p)
	}
	if err := principalRows.Err(); err != nil {
		return TableEventSummary{}, fmt.Errorf("iterate table summary principals: %w", err)
	}
	return out, nil
}
