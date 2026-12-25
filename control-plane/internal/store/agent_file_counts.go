package store

import (
	"context"
	"database/sql"
	"fmt"
	"time"
)

// MaxAgentFileCounts is the per-instance cap of reported file progress rows.
const MaxAgentFileCounts = 200

// FileCount is the delivered-row progress the agent reports for one audit file
// since its process started.
type FileCount struct {
	InstanceID    string
	FileName      string
	RowsDelivered int64
	UpdatedAt     time.Time
}

// ReplaceAgentFileCounts replaces the instance's reported file progress in one
// transaction. Empty names and non-positive row counts are skipped, duplicate
// names keep the first occurrence, and at most MaxAgentFileCounts files are kept.
func (s *Store) ReplaceAgentFileCounts(ctx context.Context, instanceID string, items []FileCount, updatedAt time.Time) error {
	ts := updatedAt.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("replace file counts of instance %s: %w", instanceID, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `DELETE FROM agent_file_counts WHERE instance_id = ?`, instanceID); err != nil {
		return fmt.Errorf("clear file counts of instance %s: %w", instanceID, err)
	}
	seen := map[string]bool{}
	for _, it := range items {
		if it.FileName == "" || it.RowsDelivered <= 0 || seen[it.FileName] {
			continue
		}
		if len(seen) >= MaxAgentFileCounts {
			break
		}
		seen[it.FileName] = true
		if _, err := tx.ExecContext(ctx, `INSERT INTO agent_file_counts
			(instance_id, file_name, rows_delivered, updated_at) VALUES (?, ?, ?, ?)
			ON CONFLICT (instance_id, file_name) DO UPDATE SET
			rows_delivered = excluded.rows_delivered, updated_at = excluded.updated_at`,
			instanceID, it.FileName, it.RowsDelivered, ts); err != nil {
			return fmt.Errorf("insert file count of instance %s: %w", instanceID, err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("replace file counts of instance %s: %w", instanceID, err)
	}
	return nil
}

// ListAgentFileCounts returns the instance's latest reported file progress
// ordered by file name.
func (s *Store) ListAgentFileCounts(ctx context.Context, instanceID string) ([]FileCount, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, file_name, rows_delivered, updated_at
		FROM agent_file_counts WHERE instance_id = ? ORDER BY file_name`, instanceID)
	if err != nil {
		return nil, fmt.Errorf("list file counts of instance %s: %w", instanceID, err)
	}
	defer rows.Close()
	out := []FileCount{}
	for rows.Next() {
		var fc FileCount
		var updated string
		if err := rows.Scan(&fc.InstanceID, &fc.FileName, &fc.RowsDelivered, &updated); err != nil {
			return nil, fmt.Errorf("scan file count of instance %s: %w", instanceID, err)
		}
		if fc.UpdatedAt, err = time.Parse(timeLayout, updated); err != nil {
			return nil, fmt.Errorf("parse updated_at of file count: %w", err)
		}
		out = append(out, fc)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate file counts of instance %s: %w", instanceID, err)
	}
	return out, nil
}

// GetInstanceAgentStartedAt returns the newest stored agent process start
// (agents.started_at) for the instance. ok is false when no agent reported one
// (older agent or before its first heartbeat with started_unix_ms).
func (s *Store) GetInstanceAgentStartedAt(ctx context.Context, instanceID string) (started time.Time, ok bool, err error) {
	var raw sql.NullString
	err = s.db.QueryRowContext(ctx, `SELECT started_at FROM agents
		WHERE instance_id = ? AND started_at IS NOT NULL AND started_at <> ''
		ORDER BY started_at DESC LIMIT 1`, instanceID).Scan(&raw)
	if err == sql.ErrNoRows {
		return time.Time{}, false, nil
	}
	if err != nil {
		return time.Time{}, false, fmt.Errorf("read agent start of instance %s: %w", instanceID, err)
	}
	if !raw.Valid || raw.String == "" {
		return time.Time{}, false, nil
	}
	started, err = time.Parse(timeLayout, raw.String)
	if err != nil {
		return time.Time{}, false, fmt.Errorf("parse agent start of instance %s: %w", instanceID, err)
	}
	return started, true, nil
}

// CountStoredEventsByFile returns, for each requested file name, the number of
// stored events of the instance whose raw JSON file_name matches it and whose
// received_at is at or after since. A zero since includes all stored history.
func (s *Store) CountStoredEventsByFile(ctx context.Context, instanceID string, since time.Time, fileNames []string) (map[string]int64, error) {
	out := map[string]int64{}
	if len(fileNames) == 0 {
		return out, nil
	}
	want := make(map[string]bool, len(fileNames))
	for _, name := range fileNames {
		want[name] = true
		out[name] = 0
	}
	rows, err := s.db.QueryContext(ctx, `SELECT CASE WHEN json_valid(raw)
			THEN CAST(json_extract(raw, '$.file_name') AS TEXT) END AS file_name, COUNT(*)
		FROM audit_events WHERE instance_id = ? AND received_at >= ? GROUP BY file_name`,
		instanceID, since.UTC().Format(timeLayout))
	if err != nil {
		return nil, fmt.Errorf("count stored events by file of instance %s: %w", instanceID, err)
	}
	defer rows.Close()
	for rows.Next() {
		var name sql.NullString
		var n int64
		if err := rows.Scan(&name, &n); err != nil {
			return nil, fmt.Errorf("scan stored events by file: %w", err)
		}
		if name.Valid && want[name.String] {
			out[name.String] = n
		}
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate stored events by file: %w", err)
	}
	return out, nil
}
