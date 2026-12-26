package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// Scopes an API token can carry.
const (
	APITokenScopeRead  = "read"
	APITokenScopeAdmin = "admin"
)

var (
	// ErrAPITokenNotFound reports an unknown API token id or token hash.
	ErrAPITokenNotFound = errors.New("api token not found")
	// ErrAPITokenRevoked reports an operation that requires an active token.
	ErrAPITokenRevoked = errors.New("api token is revoked")
)

// APIToken is a scoped bearer token. TokenHash is the hex SHA-256 of the
// secret; the secret itself is never stored.
type APIToken struct {
	ID         string
	Name       string
	Scope      string
	TokenHash  string
	CreatedBy  string
	CreatedAt  time.Time
	ExpiresAt  *time.Time
	RevokedAt  *time.Time
	LastUsedAt *time.Time
}

const apiTokenColumns = `id, name, scope, token_hash, created_by, created_at, expires_at, revoked_at, last_used_at`

// nullableStoreTime formats an optional timestamp for storage.
func nullableStoreTime(t *time.Time) any {
	if t == nil {
		return nil
	}
	return t.UTC().Format(timeLayout)
}

// storeTimePtr parses an optional stored timestamp into a pointer.
func storeTimePtr(v sql.NullString) (*time.Time, error) {
	ts, err := parseOptionalTime(v)
	if err != nil || ts.IsZero() {
		return nil, err
	}
	return &ts, nil
}

func scanAPIToken(row rowScanner) (APIToken, error) {
	var t APIToken
	var created string
	var expires, revoked, last sql.NullString
	if err := row.Scan(&t.ID, &t.Name, &t.Scope, &t.TokenHash, &t.CreatedBy, &created, &expires, &revoked, &last); err != nil {
		return APIToken{}, err
	}
	var err error
	if t.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return APIToken{}, fmt.Errorf("parse api token created_at: %w", err)
	}
	if t.ExpiresAt, err = storeTimePtr(expires); err != nil {
		return APIToken{}, fmt.Errorf("parse api token expires_at: %w", err)
	}
	if t.RevokedAt, err = storeTimePtr(revoked); err != nil {
		return APIToken{}, fmt.Errorf("parse api token revoked_at: %w", err)
	}
	if t.LastUsedAt, err = storeTimePtr(last); err != nil {
		return APIToken{}, fmt.Errorf("parse api token last_used_at: %w", err)
	}
	return t, nil
}

// CreateAPIToken stores a new scoped API token.
func (s *Store) CreateAPIToken(ctx context.Context, t APIToken) error {
	_, err := s.db.ExecContext(ctx, `INSERT INTO api_tokens
		(id, name, scope, token_hash, created_by, created_at, expires_at, revoked_at, last_used_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		t.ID, t.Name, t.Scope, t.TokenHash, t.CreatedBy, t.CreatedAt.UTC().Format(timeLayout),
		nullableStoreTime(t.ExpiresAt), nullableStoreTime(t.RevokedAt), nullableStoreTime(t.LastUsedAt))
	if err != nil {
		return fmt.Errorf("create api token: %w", err)
	}
	return nil
}

// APITokenByHash returns the token whose secret hashes to tokenHash, or
// ErrAPITokenNotFound. Revocation and expiry are checked by the caller.
func (s *Store) APITokenByHash(ctx context.Context, tokenHash string) (APIToken, error) {
	t, err := scanAPIToken(s.db.QueryRowContext(ctx,
		`SELECT `+apiTokenColumns+` FROM api_tokens WHERE token_hash = ?`, tokenHash))
	if errors.Is(err, sql.ErrNoRows) {
		return APIToken{}, ErrAPITokenNotFound
	}
	if err != nil {
		return APIToken{}, fmt.Errorf("get api token by hash: %w", err)
	}
	return t, nil
}

// ListAPITokens returns all API tokens, newest created_at first, newest
// inserted first as the tie breaker within equal created_at.
func (s *Store) ListAPITokens(ctx context.Context) ([]APIToken, error) {
	rows, err := s.db.QueryContext(ctx,
		`SELECT `+apiTokenColumns+` FROM api_tokens ORDER BY created_at DESC, rowid DESC`)
	if err != nil {
		return nil, fmt.Errorf("list api tokens: %w", err)
	}
	defer rows.Close()
	out := make([]APIToken, 0)
	for rows.Next() {
		t, err := scanAPIToken(rows)
		if err != nil {
			return nil, fmt.Errorf("scan api token: %w", err)
		}
		out = append(out, t)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate api tokens: %w", err)
	}
	return out, nil
}

type apiTokenRowQuerier interface {
	QueryRowContext(ctx context.Context, query string, args ...any) *sql.Row
}

func getAPITokenByID(ctx context.Context, q apiTokenRowQuerier, id string) (APIToken, error) {
	t, err := scanAPIToken(q.QueryRowContext(ctx,
		`SELECT `+apiTokenColumns+` FROM api_tokens WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return APIToken{}, ErrAPITokenNotFound
	}
	if err != nil {
		return APIToken{}, fmt.Errorf("get api token %s: %w", id, err)
	}
	return t, nil
}

// RotateAPIToken replaces the stored token hash of an active token, clearing
// last_used_at and preserving name, scope, expiry and created_at. It returns
// ErrAPITokenNotFound or ErrAPITokenRevoked.
func (s *Store) RotateAPIToken(ctx context.Context, id, newTokenHash string) (APIToken, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return APIToken{}, fmt.Errorf("rotate api token %s: %w", id, err)
	}
	defer func() { _ = tx.Rollback() }()
	t, err := getAPITokenByID(ctx, tx, id)
	if err != nil {
		return APIToken{}, err
	}
	if t.RevokedAt != nil {
		return APIToken{}, fmt.Errorf("rotate api token %s: %w", id, ErrAPITokenRevoked)
	}
	if _, err := tx.ExecContext(ctx,
		`UPDATE api_tokens SET token_hash = ?, last_used_at = NULL WHERE id = ?`, newTokenHash, id); err != nil {
		return APIToken{}, fmt.Errorf("rotate api token %s: %w", id, err)
	}
	if err := tx.Commit(); err != nil {
		return APIToken{}, fmt.Errorf("rotate api token %s: %w", id, err)
	}
	t.TokenHash = newTokenHash
	t.LastUsedAt = nil
	return t, nil
}

// RevokeAPIToken sets revoked_at when the token is active; an already revoked
// token keeps its original timestamp. It returns ErrAPITokenNotFound when the
// id is unknown.
func (s *Store) RevokeAPIToken(ctx context.Context, id string, now time.Time) (APIToken, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return APIToken{}, fmt.Errorf("revoke api token %s: %w", id, err)
	}
	defer func() { _ = tx.Rollback() }()
	t, err := getAPITokenByID(ctx, tx, id)
	if err != nil {
		return APIToken{}, err
	}
	if t.RevokedAt == nil {
		ts := now.UTC()
		if _, err := tx.ExecContext(ctx, `UPDATE api_tokens SET revoked_at = ? WHERE id = ?`,
			ts.Format(timeLayout), id); err != nil {
			return APIToken{}, fmt.Errorf("revoke api token %s: %w", id, err)
		}
		t.RevokedAt = &ts
	}
	if err := tx.Commit(); err != nil {
		return APIToken{}, fmt.Errorf("revoke api token %s: %w", id, err)
	}
	return t, nil
}

// TouchAPIToken records the last use of a token.
func (s *Store) TouchAPIToken(ctx context.Context, id string, now time.Time) error {
	if _, err := s.db.ExecContext(ctx, `UPDATE api_tokens SET last_used_at = ? WHERE id = ?`,
		now.UTC().Format(timeLayout), id); err != nil {
		return fmt.Errorf("touch api token %s: %w", id, err)
	}
	return nil
}
