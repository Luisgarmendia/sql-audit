package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"

	"modernc.org/sqlite"
	sqlite3 "modernc.org/sqlite/lib"
)

// ErrInstanceExists is returned by CreateInstance when the id is already taken.
var ErrInstanceExists = errors.New("instance already exists")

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
	// AuditPath is the SQL Server audit file directory/pattern the agent reads;
	// SQLAuth is "windows" or "sql" (empty is stored as "sql").
	AuditPath string
	SQLAuth   string
	CreatedAt time.Time
	UpdatedAt time.Time
	// RevokedAt/RevokedReason are set while the instance's agent certificates
	// are revoked (see RevokeInstance); read-only here, SaveInstance ignores them.
	RevokedAt     time.Time
	RevokedReason string
}

func sqlAuthOrDefault(v string) string {
	if v == "" {
		return "sql"
	}
	return v
}

// CreateInstance inserts inst with a plain INSERT, so concurrent creators of the
// same id cannot both succeed. A primary-key or unique violation is reported as
// ErrInstanceExists and leaves the stored row untouched.
func (s *Store) CreateInstance(ctx context.Context, inst InstanceRecord) error {
	if inst.ID == "" {
		return fmt.Errorf("create instance: id must not be empty")
	}
	now := time.Now().UTC()
	created, updated := inst.CreatedAt, inst.UpdatedAt
	if created.IsZero() {
		created = now
	}
	if updated.IsZero() {
		updated = now
	}
	var enc any
	if len(inst.SQLPasswordEnc) > 0 {
		enc = inst.SQLPasswordEnc
	}
	_, err := s.db.ExecContext(ctx, `INSERT INTO instances
		(id, name, engine, host, port, environment, sql_username, sql_password_enc,
		 categories, audit_path, sql_auth, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		inst.ID, inst.Name, inst.Engine, inst.Host, inst.Port, inst.Environment,
		inst.SQLUsername, enc, inst.Categories, inst.AuditPath, sqlAuthOrDefault(inst.SQLAuth),
		created.UTC().Format(timeLayout), updated.UTC().Format(timeLayout))
	if err != nil {
		var se *sqlite.Error
		if errors.As(err, &se) {
			switch se.Code() {
			case sqlite3.SQLITE_CONSTRAINT_PRIMARYKEY, sqlite3.SQLITE_CONSTRAINT_UNIQUE:
				return fmt.Errorf("create instance %s: %w", inst.ID, ErrInstanceExists)
			}
		}
		return fmt.Errorf("create instance %s: %w", inst.ID, err)
	}
	return nil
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
		 categories, audit_path, sql_auth, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET
			name = excluded.name,
			engine = excluded.engine,
			host = excluded.host,
			port = excluded.port,
			environment = excluded.environment,
			sql_username = excluded.sql_username,
			sql_password_enc = excluded.sql_password_enc,
			categories = excluded.categories,
			audit_path = excluded.audit_path,
			sql_auth = excluded.sql_auth,
			updated_at = excluded.updated_at`,
		inst.ID, inst.Name, inst.Engine, inst.Host, inst.Port, inst.Environment,
		inst.SQLUsername, enc, inst.Categories, inst.AuditPath, sqlAuthOrDefault(inst.SQLAuth),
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
		revoked sql.NullString
		reason  sql.NullString
	)
	err := s.db.QueryRowContext(ctx, `SELECT id, name, engine, host, port, environment,
		sql_username, sql_password_enc, categories, audit_path, sql_auth, created_at, updated_at,
		revoked_at, revoked_reason
		FROM instances WHERE id = ?`, id).Scan(
		&inst.ID, &inst.Name, &inst.Engine, &inst.Host, &inst.Port, &inst.Environment,
		&inst.SQLUsername, &enc, &inst.Categories, &inst.AuditPath, &inst.SQLAuth, &created, &updated,
		&revoked, &reason)
	if err != nil {
		return InstanceRecord{}, fmt.Errorf("get instance %s: %w", id, err)
	}
	if revoked.Valid {
		if inst.RevokedAt, err = time.Parse(timeLayout, revoked.String); err != nil {
			return InstanceRecord{}, fmt.Errorf("parse revoked_at of instance %s: %w", id, err)
		}
		inst.RevokedReason = reason.String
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
