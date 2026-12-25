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

// BaselineItem is one row of the current baseline snapshot.
type BaselineItem struct {
	InstanceID   string
	Section      string
	DatabaseName string
	Key          string
	Value        string
	UpdatedAt    time.Time
}

// BaselineChange is one difference detected between two complete snapshots.
// Before nil means the item was added; After nil means it was removed.
type BaselineChange struct {
	ID           int64
	InstanceID   string
	Section      string
	DatabaseName string
	Key          string
	Before       *string
	After        *string
	// Rollback, when set, is the precomputed hint of a synthesized change
	// (config alert). Stored baseline changes leave it nil and compute it on read.
	Rollback   *string
	DetectedAt time.Time
}

// Baseline retention: latest 5,000 changes per instance, at most 90 days.
const (
	baselineMaxChanges = 5000
	baselineMaxAge     = 90 * 24 * time.Hour
	baselinePresentKey = "baseline.present."
)

// BaselineSections lists the documented sections of a baseline snapshot.
var BaselineSections = map[string]bool{
	"server_config":      true,
	"server_permissions": true,
	"server_roles":       true,
	"logins":             true,
	"databases":          true,
	"db_permissions":     true,
	"db_roles":           true,
	"db_principals":      true,
}

// IsBaselineDBSection reports whether section carries a database_name.
func IsBaselineDBSection(section string) bool {
	return section == "db_permissions" || section == "db_roles" || section == "db_principals"
}

type baselineKey struct{ section, database, key string }

func baselineHasMarker(ctx context.Context, q interface {
	QueryRowContext(context.Context, string, ...any) *sql.Row
}, instanceID string) (bool, error) {
	var v string
	err := q.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, baselinePresentKey+instanceID).Scan(&v)
	if err == nil {
		return true, nil
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return false, fmt.Errorf("read baseline marker of %s: %w", instanceID, err)
	}
	var n int
	if err := q.QueryRowContext(ctx, `SELECT
		(SELECT COUNT(*) FROM baseline_items WHERE instance_id = ?) +
		(SELECT COUNT(*) FROM baseline_changes WHERE instance_id = ?)`, instanceID, instanceID).Scan(&n); err != nil {
		return false, fmt.Errorf("check baseline of %s: %w", instanceID, err)
	}
	return n > 0, nil
}

// ReplaceBaseline transactionally replaces the current snapshot of instanceID
// and records the differences against the previous snapshot. The first snapshot
// only seeds the baseline: no changes are recorded. Any error rolls the whole
// replacement back, leaving the previous snapshot untouched.
func (s *Store) ReplaceBaseline(ctx context.Context, instanceID string, items []BaselineItem, detectedAt time.Time) (int, error) {
	if instanceID == "" {
		return 0, fmt.Errorf("replace baseline: instance id must not be empty")
	}
	at := detectedAt.UTC()
	ts := at.Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, fmt.Errorf("replace baseline %s: %w", instanceID, err)
	}
	defer func() { _ = tx.Rollback() }()

	hadBaseline, err := baselineHasMarker(ctx, tx, instanceID)
	if err != nil {
		return 0, err
	}
	previous := map[baselineKey]string{}
	rows, err := tx.QueryContext(ctx, `SELECT section, database_name, key, value
		FROM baseline_items WHERE instance_id = ?`, instanceID)
	if err != nil {
		return 0, fmt.Errorf("read previous baseline %s: %w", instanceID, err)
	}
	for rows.Next() {
		var k baselineKey
		var value string
		if err := rows.Scan(&k.section, &k.database, &k.key, &value); err != nil {
			_ = rows.Close()
			return 0, fmt.Errorf("scan previous baseline %s: %w", instanceID, err)
		}
		previous[k] = value
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return 0, fmt.Errorf("iterate previous baseline %s: %w", instanceID, err)
	}
	if err := rows.Close(); err != nil {
		return 0, fmt.Errorf("close previous baseline %s: %w", instanceID, err)
	}

	current := make(map[baselineKey]BaselineItem, len(items))
	for _, item := range items {
		k := baselineKey{item.Section, item.DatabaseName, item.Key}
		current[k] = item
	}
	keys := make([]baselineKey, 0, len(current))
	for k := range current {
		keys = append(keys, k)
	}
	sort.Slice(keys, func(i, j int) bool {
		if keys[i].section != keys[j].section {
			return keys[i].section < keys[j].section
		}
		if keys[i].database != keys[j].database {
			return keys[i].database < keys[j].database
		}
		return keys[i].key < keys[j].key
	})

	changes := 0
	if hadBaseline {
		type diff struct {
			key           baselineKey
			before, after *string
		}
		var diffs []diff
		for _, k := range keys {
			now := current[k].Value
			if prev, ok := previous[k]; !ok {
				v := now
				diffs = append(diffs, diff{key: k, after: &v})
			} else if prev != now {
				b, a := prev, now
				diffs = append(diffs, diff{key: k, before: &b, after: &a})
			}
		}
		prevKeys := make([]baselineKey, 0, len(previous))
		for k := range previous {
			if _, ok := current[k]; !ok {
				prevKeys = append(prevKeys, k)
			}
		}
		sort.Slice(prevKeys, func(i, j int) bool {
			if prevKeys[i].section != prevKeys[j].section {
				return prevKeys[i].section < prevKeys[j].section
			}
			if prevKeys[i].database != prevKeys[j].database {
				return prevKeys[i].database < prevKeys[j].database
			}
			return prevKeys[i].key < prevKeys[j].key
		})
		for _, k := range prevKeys {
			b := previous[k]
			diffs = append(diffs, diff{key: k, before: &b})
		}
		stmt, err := tx.PrepareContext(ctx, `INSERT INTO baseline_changes
			(instance_id, section, database_name, key, before, after, detected_at)
			VALUES (?, ?, ?, ?, ?, ?, ?)`)
		if err != nil {
			return 0, fmt.Errorf("prepare baseline changes %s: %w", instanceID, err)
		}
		for _, d := range diffs {
			var before, after any
			if d.before != nil {
				before = *d.before
			}
			if d.after != nil {
				after = *d.after
			}
			if _, err := stmt.ExecContext(ctx, instanceID, d.key.section, d.key.database, d.key.key,
				before, after, ts); err != nil {
				_ = stmt.Close()
				return 0, fmt.Errorf("insert baseline change %s: %w", instanceID, err)
			}
			changes++
		}
		if err := stmt.Close(); err != nil {
			return 0, fmt.Errorf("close baseline changes %s: %w", instanceID, err)
		}
	}

	if _, err := tx.ExecContext(ctx, `DELETE FROM baseline_items WHERE instance_id = ?`, instanceID); err != nil {
		return 0, fmt.Errorf("clear baseline items %s: %w", instanceID, err)
	}
	itemStmt, err := tx.PrepareContext(ctx, `INSERT INTO baseline_items
		(instance_id, section, database_name, key, value, updated_at)
		VALUES (?, ?, ?, ?, ?, ?)`)
	if err != nil {
		return 0, fmt.Errorf("prepare baseline items %s: %w", instanceID, err)
	}
	for _, k := range keys {
		item := current[k]
		if _, err := itemStmt.ExecContext(ctx, instanceID, item.Section, item.DatabaseName, item.Key, item.Value, ts); err != nil {
			_ = itemStmt.Close()
			return 0, fmt.Errorf("insert baseline item %s/%s/%s: %w", instanceID, item.Section, item.Key, err)
		}
	}
	if err := itemStmt.Close(); err != nil {
		return 0, fmt.Errorf("close baseline items %s: %w", instanceID, err)
	}

	// Retention: at most 90 days and the latest 5,000 changes per instance.
	cutoff := at.Add(-baselineMaxAge).Format(timeLayout)
	if _, err := tx.ExecContext(ctx, `DELETE FROM baseline_changes
		WHERE instance_id = ? AND detected_at < ?`, instanceID, cutoff); err != nil {
		return 0, fmt.Errorf("prune baseline changes by age %s: %w", instanceID, err)
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM baseline_changes
		WHERE instance_id = ? AND id NOT IN (
			SELECT id FROM baseline_changes WHERE instance_id = ?
			ORDER BY detected_at DESC, id DESC LIMIT ?)`,
		instanceID, instanceID, baselineMaxChanges); err != nil {
		return 0, fmt.Errorf("prune baseline changes by count %s: %w", instanceID, err)
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM alarm_incident_changes
		WHERE change_id NOT IN (SELECT id FROM baseline_changes)`); err != nil {
		return 0, fmt.Errorf("prune baseline change coverage %s: %w", instanceID, err)
	}

	if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, '1')
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, baselinePresentKey+instanceID); err != nil {
		return 0, fmt.Errorf("write baseline marker %s: %w", instanceID, err)
	}
	if err := tx.Commit(); err != nil {
		return 0, fmt.Errorf("replace baseline %s: %w", instanceID, err)
	}
	return changes, nil
}

// BaselineItems returns the stored baseline items, optionally filtered by
// instance, section and database, ordered by section, database and key.
func (s *Store) BaselineItems(ctx context.Context, instanceID, section, databaseName string) ([]BaselineItem, error) {
	var conds []string
	var args []any
	if instanceID != "" {
		conds = append(conds, "instance_id = ?")
		args = append(args, instanceID)
	}
	if section != "" {
		conds = append(conds, "section = ?")
		args = append(args, section)
	}
	if databaseName != "" {
		conds = append(conds, "database_name = ?")
		args = append(args, databaseName)
	}
	where := ""
	if len(conds) > 0 {
		where = " WHERE " + strings.Join(conds, " AND ")
	}
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, section, database_name, key, value, updated_at
		FROM baseline_items`+where+` ORDER BY instance_id, section, database_name, key`, args...)
	if err != nil {
		return nil, fmt.Errorf("list baseline items: %w", err)
	}
	defer rows.Close()
	out := []BaselineItem{}
	for rows.Next() {
		var it BaselineItem
		var updated string
		if err := rows.Scan(&it.InstanceID, &it.Section, &it.DatabaseName, &it.Key, &it.Value, &updated); err != nil {
			return nil, fmt.Errorf("scan baseline item: %w", err)
		}
		if it.UpdatedAt, err = time.Parse(timeLayout, updated); err != nil {
			return nil, fmt.Errorf("parse baseline item updated_at: %w", err)
		}
		out = append(out, it)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate baseline items: %w", err)
	}
	return out, nil
}

// BaselineChanges returns recorded changes newest first, optionally filtered
// by instance and the half-open range [from, to). Zero bounds are open.
func (s *Store) BaselineChanges(ctx context.Context, instanceID string, from, to time.Time) ([]BaselineChange, error) {
	var conds []string
	var args []any
	if instanceID != "" {
		conds = append(conds, "instance_id = ?")
		args = append(args, instanceID)
	}
	if !from.IsZero() {
		conds = append(conds, "detected_at >= ?")
		args = append(args, from.UTC().Format(timeLayout))
	}
	if !to.IsZero() {
		conds = append(conds, "detected_at < ?")
		args = append(args, to.UTC().Format(timeLayout))
	}
	where := ""
	if len(conds) > 0 {
		where = " WHERE " + strings.Join(conds, " AND ")
	}
	rows, err := s.db.QueryContext(ctx, `SELECT id, instance_id, section, database_name, key,
		before, after, detected_at FROM baseline_changes`+where+` ORDER BY detected_at DESC, id DESC`, args...)
	if err != nil {
		return nil, fmt.Errorf("list baseline changes: %w", err)
	}
	defer rows.Close()
	out := []BaselineChange{}
	for rows.Next() {
		var c BaselineChange
		var before, after sql.NullString
		var detected string
		if err := rows.Scan(&c.ID, &c.InstanceID, &c.Section, &c.DatabaseName, &c.Key,
			&before, &after, &detected); err != nil {
			return nil, fmt.Errorf("scan baseline change: %w", err)
		}
		if before.Valid {
			v := before.String
			c.Before = &v
		}
		if after.Valid {
			v := after.String
			c.After = &v
		}
		if c.DetectedAt, err = time.Parse(timeLayout, detected); err != nil {
			return nil, fmt.Errorf("parse baseline change detected_at: %w", err)
		}
		out = append(out, c)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate baseline changes: %w", err)
	}
	return out, nil
}

// HasBaseline reports whether instanceID has ever delivered a complete snapshot.
func (s *Store) HasBaseline(ctx context.Context, instanceID string) (bool, error) {
	return baselineHasMarker(ctx, s.db, instanceID)
}

// InstancesWithBaseline returns the ids of instances that have a baseline snapshot.
func (s *Store) InstancesWithBaseline(ctx context.Context) (map[string]bool, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT DISTINCT instance_id FROM baseline_items
		UNION
		SELECT substr(key, ?) FROM settings WHERE key LIKE ?
		UNION
		SELECT DISTINCT instance_id FROM baseline_changes`,
		len(baselinePresentKey)+1, baselinePresentKey+"%")
	if err != nil {
		return nil, fmt.Errorf("instances with baseline: %w", err)
	}
	defer rows.Close()
	out := map[string]bool{}
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, fmt.Errorf("scan instance with baseline: %w", err)
		}
		if id != "" {
			out[id] = true
		}
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate instances with baseline: %w", err)
	}
	return out, nil
}
