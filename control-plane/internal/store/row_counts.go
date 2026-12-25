package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"
)

// Row counts toggle errors.
var (
	// ErrRowCountsDMLRequired is returned when enabling row counts on an
	// instance whose categories do not include dml.
	ErrRowCountsDMLRequired = errors.New("dml category is required before enabling row counts: enable dml first")
	// ErrRowCountsInstanceNotFound is returned when the instance does not exist.
	ErrRowCountsInstanceNotFound = errors.New("row counts instance not found")
)

// Batch and RPC completion actions carry the real row counts.
const (
	ActionBatchCompleted          = "BATCH_COMPLETED"
	ActionSensitiveBatchCompleted = "SENSITIVE_BATCH_COMPLETED"
	ActionRPCCompleted            = "RPC_COMPLETED"
	ActionSensitiveRPCCompleted   = "SENSITIVE_RPC_COMPLETED"
)

// batchActions are the actions of batch/RPC count events. They are hidden from
// lists by default and collapsed once per sequence_group_id.
var batchActions = []string{
	ActionBatchCompleted, ActionSensitiveBatchCompleted,
	ActionRPCCompleted, ActionSensitiveRPCCompleted,
}

func isBatchAction(action string) bool {
	for _, a := range batchActions {
		if action == a {
			return true
		}
	}
	return false
}

// hiddenActionsCond excludes batch rows from user-facing lists. The actions
// are constants, so the clause is fixed SQL.
const hiddenActionsCond = `action NOT IN ('BATCH_COMPLETED', 'SENSITIVE_BATCH_COMPLETED', 'RPC_COMPLETED', 'SENSITIVE_RPC_COMPLETED')`

// batchActionsIn is the SQL list of batch actions for IN clauses.
const batchActionsIn = `('BATCH_COMPLETED', 'SENSITIVE_BATCH_COMPLETED', 'RPC_COMPLETED', 'SENSITIVE_RPC_COMPLETED')`

// RowCountDatabase is one enabled database row-counts toggle plus its derived
// script state.
type RowCountDatabase struct {
	InstanceID    string
	DatabaseName  string
	Enabled       bool
	EnabledAt     time.Time
	EnabledBy     string
	ScriptApplied bool
	LastBatchAt   *time.Time
}

// categoryList splits a categories CSV the way the API does.
func categoryList(csv string) []string {
	out := make([]string, 0)
	for _, part := range strings.Split(csv, ",") {
		if c := strings.TrimSpace(part); c != "" {
			out = append(out, c)
		}
	}
	return out
}

// hasCategory reports whether csv collects category. An empty CSV means all
// categories, as in the agent and the coverage warnings.
func hasCategory(csv, category string) bool {
	parts := categoryList(csv)
	if len(parts) == 0 {
		return true
	}
	for _, p := range parts {
		if strings.EqualFold(p, category) {
			return true
		}
	}
	return false
}

// addCategory returns csv with category present; an empty CSV (all categories)
// is left untouched so adding a category does not narrow it.
func addCategory(csv, category string) string {
	if strings.TrimSpace(csv) == "" || hasCategory(csv, category) {
		return csv
	}
	return strings.TrimSpace(csv) + "," + category
}

// ListRowCounts returns the enabled row-count databases with script_applied
// (at least one batch/RPC_COMPLETED of that database since enabled_at) and the
// newest such batch time since enabled_at.
func (s *Store) ListRowCounts(ctx context.Context) ([]RowCountDatabase, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT r.instance_id, r.database_name, r.enabled_at, r.enabled_by,
		EXISTS (SELECT 1 FROM audit_events e
			WHERE e.instance_id = r.instance_id AND e.database_name = r.database_name
				AND e.action IN `+batchActionsIn+`
				AND (e.received_at >= r.enabled_at OR e.occurred_at >= r.enabled_at)) AS script_applied,
		(SELECT MAX(e.occurred_at) FROM audit_events e
			WHERE e.instance_id = r.instance_id AND e.database_name = r.database_name
				AND e.action IN `+batchActionsIn+`
				AND (e.received_at >= r.enabled_at OR e.occurred_at >= r.enabled_at)) AS last_batch_at
		FROM row_counts_databases r ORDER BY r.instance_id, r.database_name`)
	if err != nil {
		return nil, fmt.Errorf("list row counts: %w", err)
	}
	defer rows.Close()
	var out []RowCountDatabase
	for rows.Next() {
		var r RowCountDatabase
		var enabledAt string
		var last sql.NullString
		if err := rows.Scan(&r.InstanceID, &r.DatabaseName, &enabledAt, &r.EnabledBy, &r.ScriptApplied, &last); err != nil {
			return nil, fmt.Errorf("scan row count: %w", err)
		}
		r.Enabled = true
		if r.EnabledAt, err = time.Parse(timeLayout, enabledAt); err != nil {
			return nil, fmt.Errorf("parse enabled_at of row counts %s/%s: %w", r.InstanceID, r.DatabaseName, err)
		}
		if last.Valid && last.String != "" {
			t, err := time.Parse(timeLayout, last.String)
			if err != nil {
				return nil, fmt.Errorf("parse last_batch_at of row counts %s/%s: %w", r.InstanceID, r.DatabaseName, err)
			}
			r.LastBatchAt = &t
		}
		out = append(out, r)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate row counts: %w", err)
	}
	return out, nil
}

// SetRowCounts enables or disables row counts for one database. Enabling
// requires dml in the instance categories and adds admin to them; disabling
// removes only the row_counts_databases row (the SQL audit group stays until
// the DBA removes it). It returns the stored toggle and the instance categories.
func (s *Store) SetRowCounts(ctx context.Context, instanceID, databaseName, by string, enabled bool, now time.Time) (RowCountDatabase, []string, error) {
	if strings.TrimSpace(instanceID) == "" || strings.TrimSpace(databaseName) == "" {
		return RowCountDatabase{}, nil, fmt.Errorf("set row counts: instance_id and database_name are required")
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return RowCountDatabase{}, nil, fmt.Errorf("set row counts %s/%s: %w", instanceID, databaseName, err)
	}
	defer func() { _ = tx.Rollback() }()
	var csv string
	if err := tx.QueryRowContext(ctx, `SELECT categories FROM instances WHERE id = ?`, instanceID).Scan(&csv); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return RowCountDatabase{}, nil, fmt.Errorf("set row counts %s/%s: %w", instanceID, databaseName, ErrRowCountsInstanceNotFound)
		}
		return RowCountDatabase{}, nil, fmt.Errorf("set row counts %s/%s: %w", instanceID, databaseName, err)
	}
	at := now.UTC()
	if !enabled {
		if _, err := tx.ExecContext(ctx, `DELETE FROM row_counts_databases WHERE instance_id = ? AND database_name = ?`,
			instanceID, databaseName); err != nil {
			return RowCountDatabase{}, nil, fmt.Errorf("disable row counts %s/%s: %w", instanceID, databaseName, err)
		}
		if err := tx.Commit(); err != nil {
			return RowCountDatabase{}, nil, fmt.Errorf("disable row counts %s/%s: %w", instanceID, databaseName, err)
		}
		return RowCountDatabase{InstanceID: instanceID, DatabaseName: databaseName, Enabled: false}, categoryList(csv), nil
	}
	if !hasCategory(csv, "dml") {
		return RowCountDatabase{}, nil, fmt.Errorf("enable row counts %s/%s: %w", instanceID, databaseName, ErrRowCountsDMLRequired)
	}
	updated := addCategory(csv, "admin")
	if updated != csv {
		if _, err := tx.ExecContext(ctx, `UPDATE instances SET categories = ?, updated_at = ? WHERE id = ?`,
			updated, at.Format(timeLayout), instanceID); err != nil {
			return RowCountDatabase{}, nil, fmt.Errorf("enable row counts %s/%s: update categories: %w", instanceID, databaseName, err)
		}
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO row_counts_databases
		(instance_id, database_name, enabled_at, enabled_by) VALUES (?, ?, ?, ?)
		ON CONFLICT (instance_id, database_name) DO UPDATE SET
			enabled_at = excluded.enabled_at, enabled_by = excluded.enabled_by`,
		instanceID, databaseName, at.Format(timeLayout), by); err != nil {
		return RowCountDatabase{}, nil, fmt.Errorf("enable row counts %s/%s: %w", instanceID, databaseName, err)
	}
	if err := tx.Commit(); err != nil {
		return RowCountDatabase{}, nil, fmt.Errorf("enable row counts %s/%s: %w", instanceID, databaseName, err)
	}
	return RowCountDatabase{InstanceID: instanceID, DatabaseName: databaseName, Enabled: true,
		EnabledAt: at, EnabledBy: by}, categoryList(updated), nil
}

// RowCountsEnabled reports whether row counts are enabled for the database.
func (s *Store) RowCountsEnabled(ctx context.Context, instanceID, databaseName string) (bool, error) {
	var n int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM row_counts_databases
		WHERE instance_id = ? AND database_name = ?`, instanceID, databaseName).Scan(&n); err != nil {
		return false, fmt.Errorf("row counts enabled %s/%s: %w", instanceID, databaseName, err)
	}
	return n > 0, nil
}

// EnabledRowCountDatabases returns the enabled (instance, database) pairs.
func (s *Store) EnabledRowCountDatabases(ctx context.Context) (map[string]bool, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, database_name FROM row_counts_databases`)
	if err != nil {
		return nil, fmt.Errorf("enabled row count databases: %w", err)
	}
	defer rows.Close()
	out := map[string]bool{}
	for rows.Next() {
		var instanceID, databaseName string
		if err := rows.Scan(&instanceID, &databaseName); err != nil {
			return nil, fmt.Errorf("scan enabled row count database: %w", err)
		}
		out[rowCountsKey(instanceID, databaseName)] = true
	}
	return out, rows.Err()
}

func rowCountsKey(instanceID, databaseName string) string {
	return instanceID + "\x00" + databaseName
}
