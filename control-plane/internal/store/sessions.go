package store

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"errors"
	"fmt"
	"strings"
	"time"
)

// MaxSessionLifetime is the hard upper bound on any directory-login session.
const MaxSessionLifetime = 168 * time.Hour

// ErrSessionNotFound reports an unknown session token hash.
var ErrSessionNotFound = errors.New("session not found")

type execer interface {
	ExecContext(ctx context.Context, query string, args ...any) (sql.Result, error)
}

func normalizeSessionUsername(username string) string {
	return strings.ToLower(strings.TrimSpace(username))
}

func deleteSessionsForUsername(ctx context.Context, ex execer, username string) (int64, error) {
	res, err := ex.ExecContext(ctx, `DELETE FROM auth_sessions WHERE lower(trim(username)) = ?`, normalizeSessionUsername(username))
	if err != nil {
		return 0, fmt.Errorf("delete sessions for user: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, fmt.Errorf("delete sessions for user: %w", err)
	}
	return n, nil
}

// DeleteSessionsByUsername removes every session belonging to username
// (case-insensitive) and returns how many were deleted.
func (s *Store) DeleteSessionsByUsername(ctx context.Context, username string) (int64, error) {
	return deleteSessionsForUsername(ctx, s.db, username)
}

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

// SessionID returns the public identifier of a session: the first 16
// lowercase hex characters of SHA-256(token_hash). The full token hash is
// never exposed.
func SessionID(tokenHash string) string {
	sum := sha256.Sum256([]byte(tokenHash))
	return hex.EncodeToString(sum[:])[:16]
}

func scanSessionRow(row rowScanner) (Session, error) {
	var sess Session
	var created, expires, seen string
	if err := row.Scan(&sess.TokenHash, &sess.Username, &sess.DisplayName, &sess.Role, &created, &expires, &seen); err != nil {
		return Session{}, err
	}
	var err error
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

// SessionByHash returns the session for a token hash, or ErrSessionNotFound.
func (s *Store) SessionByHash(ctx context.Context, tokenHash string) (Session, error) {
	sess, err := scanSessionRow(s.db.QueryRowContext(ctx, `SELECT token_hash, username, display_name, role, created_at, expires_at, last_seen_at
		FROM auth_sessions WHERE token_hash = ?`, tokenHash))
	if errors.Is(err, sql.ErrNoRows) {
		return Session{}, ErrSessionNotFound
	}
	if err != nil {
		return Session{}, fmt.Errorf("get session: %w", err)
	}
	return sess, nil
}

// ListSessions returns every stored session, newest created_at first with
// token_hash ascending as the deterministic tie breaker.
func (s *Store) ListSessions(ctx context.Context) ([]Session, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT token_hash, username, display_name, role, created_at, expires_at, last_seen_at
		FROM auth_sessions ORDER BY created_at DESC, token_hash ASC`)
	if err != nil {
		return nil, fmt.Errorf("list sessions: %w", err)
	}
	defer rows.Close()
	out := make([]Session, 0)
	for rows.Next() {
		sess, err := scanSessionRow(rows)
		if err != nil {
			return nil, fmt.Errorf("list sessions: %w", err)
		}
		out = append(out, sess)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("list sessions: %w", err)
	}
	return out, nil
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

// DeleteSessionByID deletes the session whose public id (SessionID of its
// token hash) matches id, revoking every session of that user. It reports
// whether a session was deleted.
func (s *Store) DeleteSessionByID(ctx context.Context, id string) (bool, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return false, fmt.Errorf("delete session by id: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	rows, err := tx.QueryContext(ctx, `SELECT token_hash, username FROM auth_sessions`)
	if err != nil {
		return false, fmt.Errorf("list sessions for delete: %w", err)
	}
	matched := false
	username := ""
	for rows.Next() {
		var hash, user string
		if err := rows.Scan(&hash, &user); err != nil {
			_ = rows.Close()
			return false, fmt.Errorf("scan session for delete: %w", err)
		}
		if SessionID(hash) == id {
			matched = true
			username = user
		}
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return false, fmt.Errorf("iterate sessions for delete: %w", err)
	}
	if err := rows.Close(); err != nil {
		return false, fmt.Errorf("close sessions for delete: %w", err)
	}
	if !matched {
		return false, nil
	}
	if _, err := deleteSessionsForUsername(ctx, tx, username); err != nil {
		return false, err
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("delete session by id: %w", err)
	}
	return true, nil
}

// PurgeExpiredSessions deletes sessions past their expiry or past the hard
// lifetime bound and returns how many were removed.
func (s *Store) PurgeExpiredSessions(ctx context.Context, now time.Time) (int64, error) {
	cutoff := now.Add(-MaxSessionLifetime).UTC().Format(timeLayout)
	res, err := s.db.ExecContext(ctx, `DELETE FROM auth_sessions WHERE expires_at <= ? OR created_at <= ?`,
		now.UTC().Format(timeLayout), cutoff)
	if err != nil {
		return 0, fmt.Errorf("purge sessions: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, fmt.Errorf("purge sessions: %w", err)
	}
	return n, nil
}
