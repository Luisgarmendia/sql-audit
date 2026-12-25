package store

import (
	"context"
	"fmt"
)

// instanceExists reports whether an instance with id is registered.
func (s *Store) instanceExists(ctx context.Context, id string) (bool, error) {
	var n int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM instances WHERE id = ?`, id).Scan(&n); err != nil {
		return false, fmt.Errorf("check instance %s: %w", id, err)
	}
	return n > 0, nil
}
