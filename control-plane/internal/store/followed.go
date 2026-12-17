package store

import (
	"context"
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

var followedActions = map[string]bool{
	"SELECT": true,
	"INSERT": true,
	"UPDATE": true,
	"DELETE": true,
}

// FollowedTable is one table followed for audit in a database.
type FollowedTable struct {
	InstanceID   string
	DatabaseName string
	SchemaName   string
	TableName    string
	Actions      []string
	Label        string
	CreatedAt    time.Time
	UpdatedAt    time.Time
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

// UpsertFollowedTable inserts or updates a followed table by its four-name
// key. CreatedAt is set on insert and preserved by later upserts; UpdatedAt
// defaults to now when zero.
func (s *Store) UpsertFollowedTable(ctx context.Context, ft FollowedTable) (FollowedTable, error) {
	if ft.InstanceID == "" || ft.DatabaseName == "" || ft.SchemaName == "" || ft.TableName == "" {
		return FollowedTable{}, fmt.Errorf("upsert followed table: instance, database, schema and table are required")
	}
	actions, err := NormalizeFollowedActions(ft.Actions)
	if err != nil {
		return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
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
		(instance_id, database_name, schema_name, table_name, actions, label, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (instance_id, database_name, schema_name, table_name) DO UPDATE SET
			actions = excluded.actions,
			label = excluded.label,
			updated_at = excluded.updated_at`,
		ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName,
		strings.Join(actions, ","), ft.Label, createdTS, updatedTS); err != nil {
		return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	var storedCreated string
	if err := tx.QueryRowContext(ctx, `SELECT created_at FROM followed_tables
		WHERE instance_id = ? AND database_name = ? AND schema_name = ? AND table_name = ?`,
		ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName).Scan(&storedCreated); err != nil {
		return FollowedTable{}, fmt.Errorf("read followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	if err := tx.Commit(); err != nil {
		return FollowedTable{}, fmt.Errorf("upsert followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	createdAt, err := time.Parse(timeLayout, storedCreated)
	if err != nil {
		return FollowedTable{}, fmt.Errorf("parse created_at of followed table %s/%s/%s.%s: %w",
			ft.InstanceID, ft.DatabaseName, ft.SchemaName, ft.TableName, err)
	}
	return FollowedTable{
		InstanceID: ft.InstanceID, DatabaseName: ft.DatabaseName,
		SchemaName: ft.SchemaName, TableName: ft.TableName,
		Actions: actions, Label: ft.Label, CreatedAt: createdAt, UpdatedAt: updated.UTC(),
	}, nil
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

const followedTableColumns = `instance_id, database_name, schema_name, table_name, actions, label, created_at, updated_at`

func scanFollowedTable(sc eventScanner) (FollowedTable, error) {
	var ft FollowedTable
	var actions, created, updated string
	if err := sc.Scan(&ft.InstanceID, &ft.DatabaseName, &ft.SchemaName, &ft.TableName,
		&actions, &ft.Label, &created, &updated); err != nil {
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
	return ft, nil
}

// ListFollowedTables returns every followed table ordered by instance,
// database, schema and table.
func (s *Store) ListFollowedTables(ctx context.Context) ([]FollowedTable, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+followedTableColumns+` FROM followed_tables
		ORDER BY instance_id, database_name, schema_name, table_name`)
	if err != nil {
		return nil, fmt.Errorf("list followed tables: %w", err)
	}
	defer rows.Close()
	var out []FollowedTable
	for rows.Next() {
		ft, err := scanFollowedTable(rows)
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
// an instance ordered by schema and table.
func (s *Store) ListFollowedTablesForDatabase(ctx context.Context, instanceID, databaseName string) ([]FollowedTable, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+followedTableColumns+` FROM followed_tables
		WHERE instance_id = ? AND database_name = ?
		ORDER BY schema_name, table_name`, instanceID, databaseName)
	if err != nil {
		return nil, fmt.Errorf("list followed tables %s/%s: %w", instanceID, databaseName, err)
	}
	defer rows.Close()
	var out []FollowedTable
	for rows.Next() {
		ft, err := scanFollowedTable(rows)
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
