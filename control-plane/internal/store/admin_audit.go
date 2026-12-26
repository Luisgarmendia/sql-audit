package store

import (
	"context"
	"fmt"
	"time"
)

const (
	// AdminAuditRetention is how long admin action audit entries are kept.
	AdminAuditRetention = 90 * 24 * time.Hour
	// AdminAuditKeep is the maximum number of newest entries always kept.
	AdminAuditKeep = 10000
)

// AdminAuditEntry is one recorded admin mutation.
type AdminAuditEntry struct {
	ID     int64
	At     time.Time
	Actor  string
	Method string
	Path   string
	Status int
}

// InsertAdminAudit records one admin action.
func (s *Store) InsertAdminAudit(ctx context.Context, e AdminAuditEntry) error {
	if _, err := s.db.ExecContext(ctx, `INSERT INTO admin_audit (at, actor, method, path, status)
		VALUES (?, ?, ?, ?, ?)`,
		e.At.UTC().Format(timeLayout), e.Actor, e.Method, e.Path, e.Status); err != nil {
		return fmt.Errorf("insert admin audit: %w", err)
	}
	return nil
}

// ListAdminAudit returns entries newest first (id desc). beforeID > 0 only
// returns entries older than that id. hasMore reports whether older rows
// remain beyond the returned page.
func (s *Store) ListAdminAudit(ctx context.Context, beforeID int64, limit int) ([]AdminAuditEntry, bool, error) {
	if limit < 1 {
		return nil, false, fmt.Errorf("list admin audit: limit must be positive")
	}
	query := `SELECT id, at, actor, method, path, status FROM admin_audit`
	args := make([]any, 0, 2)
	if beforeID > 0 {
		query += ` WHERE id < ?`
		args = append(args, beforeID)
	}
	query += ` ORDER BY id DESC LIMIT ?`
	args = append(args, limit+1)
	rows, err := s.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, false, fmt.Errorf("list admin audit: %w", err)
	}
	defer rows.Close()
	out := make([]AdminAuditEntry, 0, limit)
	for rows.Next() {
		var e AdminAuditEntry
		var at string
		if err := rows.Scan(&e.ID, &at, &e.Actor, &e.Method, &e.Path, &e.Status); err != nil {
			return nil, false, fmt.Errorf("scan admin audit: %w", err)
		}
		if e.At, err = time.Parse(timeLayout, at); err != nil {
			return nil, false, fmt.Errorf("parse admin audit at: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, false, fmt.Errorf("iterate admin audit: %w", err)
	}
	hasMore := len(out) > limit
	if hasMore {
		out = out[:limit]
	}
	return out, hasMore, nil
}

// PruneAdminAudit deletes entries older than AdminAuditRetention and then
// trims any rows beyond the newest AdminAuditKeep. It returns how many rows
// were deleted.
func (s *Store) PruneAdminAudit(ctx context.Context, now time.Time) (int64, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, fmt.Errorf("prune admin audit: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	cutoff := now.Add(-AdminAuditRetention).UTC().Format(timeLayout)
	res, err := tx.ExecContext(ctx, `DELETE FROM admin_audit WHERE at < ?`, cutoff)
	if err != nil {
		return 0, fmt.Errorf("prune admin audit: %w", err)
	}
	deleted, err := res.RowsAffected()
	if err != nil {
		return 0, fmt.Errorf("prune admin audit: %w", err)
	}
	res, err = tx.ExecContext(ctx, `DELETE FROM admin_audit
		WHERE id < COALESCE((SELECT id FROM admin_audit ORDER BY id DESC LIMIT 1 OFFSET ?), 0)`,
		AdminAuditKeep-1)
	if err != nil {
		return 0, fmt.Errorf("prune admin audit over keep: %w", err)
	}
	over, err := res.RowsAffected()
	if err != nil {
		return 0, fmt.Errorf("prune admin audit over keep: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return 0, fmt.Errorf("prune admin audit: %w", err)
	}
	return deleted + over, nil
}
