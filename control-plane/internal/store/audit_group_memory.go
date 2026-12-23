package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
)

// RememberedGroupsSpec names the entry ingest appends to a stored SpecState to
// carry what the control plane remembers: its groups were reported by this
// instance before. It is not a specification SQL Server reported.
const RememberedGroupsSpec = "controld:remembered"

// auditGroupMemoryPrefix starts the settings key of each instance's memory.
const auditGroupMemoryPrefix = "audit.group_memory."

// AuditGroupMemory returns what was remembered for instanceID, "" when nothing.
func (s *Store) AuditGroupMemory(ctx context.Context, instanceID string) (string, error) {
	var v string
	err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, auditGroupMemoryPrefix+instanceID).Scan(&v)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return "", fmt.Errorf("read audit group memory of %s: %w", instanceID, err)
	}
	return v, nil
}

// SetAuditGroupMemory stores value as the memory of instanceID.
func (s *Store) SetAuditGroupMemory(ctx context.Context, instanceID, value string) error {
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, auditGroupMemoryPrefix+instanceID, value); err != nil {
		return fmt.Errorf("write audit group memory of %s: %w", instanceID, err)
	}
	return nil
}

// DeleteAuditGroupMemory forgets instanceID.
func (s *Store) DeleteAuditGroupMemory(ctx context.Context, instanceID string) error {
	if _, err := s.db.ExecContext(ctx, `DELETE FROM settings WHERE key = ?`, auditGroupMemoryPrefix+instanceID); err != nil {
		return fmt.Errorf("delete audit group memory of %s: %w", instanceID, err)
	}
	return nil
}
