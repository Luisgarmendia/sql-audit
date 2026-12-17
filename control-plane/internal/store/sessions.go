package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// ErrSessionNotFound reports an unknown session token hash.
var ErrSessionNotFound = errors.New("session not found")

// Session is a directory-login session. TokenHash is the hex SHA-256 of the
// bearer token; the token itself is never stored.
type Session struct {
	TokenHash   string
	Username    string
	DisplayName string
	Role        string
	CreatedAt   time.Time
	ExpiresAt   time.Time
	LastSeenAt  time.Time
}

// CreateSession stores a new session.
func (s *Store) CreateSession(ctx context.Context, sess Session) error {
	_, err := s.db.ExecContext(ctx, `INSERT INTO auth_sessions
		(token_hash, username, display_name, role, created_at, expires_at, last_seen_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)`,
		sess.TokenHash, sess.Username, sess.DisplayName, sess.Role,
		sess.CreatedAt.UTC().Format(timeLayout), sess.ExpiresAt.UTC().Format(timeLayout), sess.LastSeenAt.UTC().Format(timeLayout))
	if err != nil {
		return fmt.Errorf("create session: %w", err)
	}
	return nil
}

// SessionByHash returns the session for a token hash, or ErrSessionNotFound.
func (s *Store) SessionByHash(ctx context.Context, tokenHash string) (Session, error) {
	var sess Session
	var created, expires, seen string
	err := s.db.QueryRowContext(ctx, `SELECT token_hash, username, display_name, role, created_at, expires_at, last_seen_at
		FROM auth_sessions WHERE token_hash = ?`, tokenHash).
		Scan(&sess.TokenHash, &sess.Username, &sess.DisplayName, &sess.Role, &created, &expires, &seen)
	if errors.Is(err, sql.ErrNoRows) {
		return Session{}, ErrSessionNotFound
	}
	if err != nil {
		return Session{}, fmt.Errorf("get session: %w", err)
	}
	for _, p := range []struct {
		dst *time.Time
		src string
	}{{&sess.CreatedAt, created}, {&sess.ExpiresAt, expires}, {&sess.LastSeenAt, seen}} {
		if *p.dst, err = time.Parse(timeLayout, p.src); err != nil {
			return Session{}, fmt.Errorf("parse session time: %w", err)
		}
	}
	return sess, nil
}

// TouchSession records activity on a session.
func (s *Store) TouchSession(ctx context.Context, tokenHash string, now time.Time) error {
	if _, err := s.db.ExecContext(ctx, `UPDATE auth_sessions SET last_seen_at = ? WHERE token_hash = ?`,
		now.UTC().Format(timeLayout), tokenHash); err != nil {
		return fmt.Errorf("touch session: %w", err)
	}
	return nil
}

// DeleteSession revokes a session; an unknown hash is not an error.
func (s *Store) DeleteSession(ctx context.Context, tokenHash string) error {
	if _, err := s.db.ExecContext(ctx, `DELETE FROM auth_sessions WHERE token_hash = ?`, tokenHash); err != nil {
		return fmt.Errorf("delete session: %w", err)
	}
	return nil
}

// PurgeExpiredSessions deletes sessions that expired at or before now and
// returns how many were removed.
func (s *Store) PurgeExpiredSessions(ctx context.Context, now time.Time) (int64, error) {
	res, err := s.db.ExecContext(ctx, `DELETE FROM auth_sessions WHERE expires_at <= ?`, now.UTC().Format(timeLayout))
	if err != nil {
		return 0, fmt.Errorf("purge sessions: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, fmt.Errorf("purge sessions: %w", err)
	}
	return n, nil
}
