package store

import (
	"context"
	"fmt"
	"time"
)

// InstanceRecord is the full instances row: provisioning metadata, audit
// categories and the encrypted SQL password (SQLPasswordEnc holds the sealed
// secret, never plaintext; nil when no password is configured). The read
// API's Instance type in query.go is a lighter list projection and stays
// unchanged.
type InstanceRecord struct {
	ID             string
	Name           string
	Engine         string
	Host           string
	Port           int
	Environment    string
	SQLUsername    string
	SQLPasswordEnc []byte
	Categories     string
	CreatedAt      time.Time
	UpdatedAt      time.Time
}

// SaveInstance inserts or updates inst by id. CreatedAt is set on insert and
// preserved by later saves; UpdatedAt defaults to now when zero.
func (s *Store) SaveInstance(ctx context.Context, inst InstanceRecord) error {
	if inst.ID == "" {
		return fmt.Errorf("save instance: id must not be empty")
	}
	now := time.Now().UTC()
	created := inst.CreatedAt
	if created.IsZero() {
		created = now
	}
	updated := inst.UpdatedAt
	if updated.IsZero() {
		updated = now
	}
	var enc any
	if len(inst.SQLPasswordEnc) > 0 {
		enc = inst.SQLPasswordEnc
	}
	_, err := s.db.ExecContext(ctx, `INSERT INTO instances
		(id, name, engine, host, port, environment, sql_username, sql_password_enc,
		 categories, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET
			name = excluded.name,
			engine = excluded.engine,
			host = excluded.host,
			port = excluded.port,
			environment = excluded.environment,
			sql_username = excluded.sql_username,
			sql_password_enc = excluded.sql_password_enc,
			categories = excluded.categories,
			updated_at = excluded.updated_at`,
		inst.ID, inst.Name, inst.Engine, inst.Host, inst.Port, inst.Environment,
		inst.SQLUsername, enc, inst.Categories,
		created.UTC().Format(timeLayout), updated.UTC().Format(timeLayout))
	if err != nil {
		return fmt.Errorf("save instance %s: %w", inst.ID, err)
	}
	return nil
}

// GetInstance returns the full instance row for id, or an error wrapping
// sql.ErrNoRows when it does not exist.
func (s *Store) GetInstance(ctx context.Context, id string) (InstanceRecord, error) {
	var (
		inst    InstanceRecord
		created string
		updated string
		enc     []byte
	)
	err := s.db.QueryRowContext(ctx, `SELECT id, name, engine, host, port, environment,
		sql_username, sql_password_enc, categories, created_at, updated_at
		FROM instances WHERE id = ?`, id).Scan(
		&inst.ID, &inst.Name, &inst.Engine, &inst.Host, &inst.Port, &inst.Environment,
		&inst.SQLUsername, &enc, &inst.Categories, &created, &updated)
	if err != nil {
		return InstanceRecord{}, fmt.Errorf("get instance %s: %w", id, err)
	}
	inst.SQLPasswordEnc = enc
	if inst.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return InstanceRecord{}, fmt.Errorf("parse created_at of instance %s: %w", id, err)
	}
	if updated != "" {
		if inst.UpdatedAt, err = time.Parse(timeLayout, updated); err != nil {
			return InstanceRecord{}, fmt.Errorf("parse updated_at of instance %s: %w", id, err)
		}
	}
	return inst, nil
}
