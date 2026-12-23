package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
)

const platformTimeZoneKey = "platform.timezone"

// LoadTimeZone returns the stored platform time zone name, "" when never
// saved. It does not validate it: see reports.PlatformLocation.
func (s *Store) LoadTimeZone(ctx context.Context) (string, error) {
	var name string
	err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, platformTimeZoneKey).Scan(&name)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return "", fmt.Errorf("read platform time zone: %w", err)
	}
	return name, nil
}

// SaveTimeZone stores the platform time zone name, which the caller validated.
func (s *Store) SaveTimeZone(ctx context.Context, name string) error {
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, platformTimeZoneKey, name); err != nil {
		return fmt.Errorf("save platform time zone: %w", err)
	}
	return nil
}
