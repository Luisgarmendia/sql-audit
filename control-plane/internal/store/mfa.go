package store

import (
	"context"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
)

const mfaSecretAADPrefix = "sqlaudit-mfa-secret-v1:"

// ErrMFAAlreadyEnrolled reports an enroll attempt for a confirmed enrollment.
var ErrMFAAlreadyEnrolled = errors.New("mfa is already enrolled")

// MFAEnrollment is one directory user's TOTP enrollment. Secret is plaintext
// in memory only; it is stored sealed with the master key.
type MFAEnrollment struct {
	Username       string
	Secret         string
	Pending        bool
	RecoveryHashes []string
	LastStep       int64
	CreatedAt      time.Time
	ConfirmedAt    *time.Time
}

func normalizeMFAUsername(username string) string {
	return strings.ToLower(strings.TrimSpace(username))
}

func mfaSecretAAD(username string) string {
	return mfaSecretAADPrefix + username
}

// GetMFAEnrollment returns the stored enrollment for username, decrypting the
// TOTP secret with masterKey. ok is false when no enrollment exists.
func (s *Store) GetMFAEnrollment(ctx context.Context, masterKey []byte, username string) (MFAEnrollment, bool, error) {
	username = normalizeMFAUsername(username)
	var e MFAEnrollment
	var secretText, hashesText, created string
	var pending int
	var confirmed sql.NullString
	err := s.db.QueryRowContext(ctx, `SELECT username, secret, pending, recovery_hashes, last_step, created_at, confirmed_at
		FROM mfa_enrollments WHERE username = ?`, username).
		Scan(&e.Username, &secretText, &pending, &hashesText, &e.LastStep, &created, &confirmed)
	if errors.Is(err, sql.ErrNoRows) {
		return MFAEnrollment{}, false, nil
	}
	if err != nil {
		return MFAEnrollment{}, false, fmt.Errorf("get mfa enrollment: %w", err)
	}
	blob, err := base64.StdEncoding.DecodeString(secretText)
	if err != nil {
		return MFAEnrollment{}, false, fmt.Errorf("decode mfa secret: %w", ErrOpenSecret)
	}
	plain, err := OpenSecret(masterKey, blob, mfaSecretAAD(username))
	if err != nil {
		return MFAEnrollment{}, false, fmt.Errorf("open mfa secret: %w", err)
	}
	e.Secret = string(plain)
	e.Pending = pending != 0
	if err := json.Unmarshal([]byte(hashesText), &e.RecoveryHashes); err != nil {
		return MFAEnrollment{}, false, fmt.Errorf("parse mfa recovery hashes: %w", err)
	}
	if e.RecoveryHashes == nil {
		e.RecoveryHashes = []string{}
	}
	if e.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return MFAEnrollment{}, false, fmt.Errorf("parse mfa created_at: %w", err)
	}
	if confirmed.Valid && confirmed.String != "" {
		ts, err := time.Parse(timeLayout, confirmed.String)
		if err != nil {
			return MFAEnrollment{}, false, fmt.Errorf("parse mfa confirmed_at: %w", err)
		}
		e.ConfirmedAt = &ts
	}
	return e, true, nil
}

// CreateMFAEnrollment stores a pending enrollment, sealing secret with
// masterKey. A pending enrollment is replaced; a confirmed one returns
// ErrMFAAlreadyEnrolled without changing stored state.
func (s *Store) CreateMFAEnrollment(ctx context.Context, masterKey []byte, username, secret string, recoveryHashes []string, now time.Time) error {
	username = normalizeMFAUsername(username)
	if username == "" {
		return errors.New("mfa username is required")
	}
	blob, err := SealSecret(masterKey, []byte(secret), mfaSecretAAD(username))
	if err != nil {
		return fmt.Errorf("seal mfa secret: %w", err)
	}
	if recoveryHashes == nil {
		recoveryHashes = []string{}
	}
	hashesJSON, err := json.Marshal(recoveryHashes)
	if err != nil {
		return fmt.Errorf("encode mfa recovery hashes: %w", err)
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("create mfa enrollment: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	var pending int
	err = tx.QueryRowContext(ctx, `SELECT pending FROM mfa_enrollments WHERE username = ?`, username).Scan(&pending)
	switch {
	case errors.Is(err, sql.ErrNoRows):
	case err != nil:
		return fmt.Errorf("check mfa enrollment: %w", err)
	case pending == 0:
		return fmt.Errorf("create mfa enrollment %s: %w", username, ErrMFAAlreadyEnrolled)
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO mfa_enrollments
		(username, secret, pending, recovery_hashes, last_step, created_at, confirmed_at)
		VALUES (?, ?, 1, ?, 0, ?, NULL)
		ON CONFLICT (username) DO UPDATE SET
			secret = excluded.secret,
			pending = 1,
			recovery_hashes = excluded.recovery_hashes,
			last_step = 0,
			created_at = excluded.created_at,
			confirmed_at = NULL`,
		username, base64.StdEncoding.EncodeToString(blob), string(hashesJSON), now.UTC().Format(timeLayout)); err != nil {
		return fmt.Errorf("create mfa enrollment: %w", err)
	}
	// Any MFA enrollment change invalidates every session of that user.
	if _, err := deleteSessionsForUsername(ctx, tx, username); err != nil {
		return fmt.Errorf("create mfa enrollment: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("create mfa enrollment: %w", err)
	}
	return nil
}

// ConfirmMFAEnrollment turns a pending enrollment into an active one, storing
// the accepted TOTP step and confirmation time. It reports whether a pending
// enrollment was confirmed.
func (s *Store) ConfirmMFAEnrollment(ctx context.Context, username string, now time.Time, step int64) (bool, error) {
	username = normalizeMFAUsername(username)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return false, fmt.Errorf("confirm mfa enrollment: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	res, err := tx.ExecContext(ctx, `UPDATE mfa_enrollments
		SET pending = 0, confirmed_at = ?, last_step = ?
		WHERE username = ? AND pending = 1`,
		now.UTC().Format(timeLayout), step, username)
	if err != nil {
		return false, fmt.Errorf("confirm mfa enrollment: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, fmt.Errorf("confirm mfa enrollment: %w", err)
	}
	if n == 0 {
		return false, nil
	}
	if _, err := deleteSessionsForUsername(ctx, tx, username); err != nil {
		return false, fmt.Errorf("confirm mfa enrollment: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("confirm mfa enrollment: %w", err)
	}
	return true, nil
}

// DeleteMFAEnrollment removes the enrollment for username and reports whether
// one existed. Removing an enrollment invalidates every session of the user.
func (s *Store) DeleteMFAEnrollment(ctx context.Context, username string) (bool, error) {
	username = normalizeMFAUsername(username)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return false, fmt.Errorf("delete mfa enrollment: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	res, err := tx.ExecContext(ctx, `DELETE FROM mfa_enrollments WHERE username = ?`, username)
	if err != nil {
		return false, fmt.Errorf("delete mfa enrollment: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, fmt.Errorf("delete mfa enrollment: %w", err)
	}
	if n == 0 {
		return false, nil
	}
	if _, err := deleteSessionsForUsername(ctx, tx, username); err != nil {
		return false, fmt.Errorf("delete mfa enrollment: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("delete mfa enrollment: %w", err)
	}
	return true, nil
}

// AcceptMFAStep records a TOTP step for a confirmed enrollment only when it is
// strictly newer than the stored step. It reports whether the step was accepted.
func (s *Store) AcceptMFAStep(ctx context.Context, username string, step int64) (bool, error) {
	res, err := s.db.ExecContext(ctx, `UPDATE mfa_enrollments SET last_step = ?
		WHERE username = ? AND pending = 0 AND last_step < ?`,
		step, normalizeMFAUsername(username), step)
	if err != nil {
		return false, fmt.Errorf("accept mfa step: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, fmt.Errorf("accept mfa step: %w", err)
	}
	return n > 0, nil
}

// ConsumeMFARecoveryHash removes one occurrence of hash from a confirmed
// enrollment's recovery hashes and upgrades any remaining old-format hashes to
// the keyed format. It reports whether a hash was removed.
func (s *Store) ConsumeMFARecoveryHash(ctx context.Context, masterKey []byte, username, hash string) (bool, error) {
	username = normalizeMFAUsername(username)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return false, fmt.Errorf("consume mfa recovery code: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	var pending int
	var raw string
	err = tx.QueryRowContext(ctx, `SELECT pending, recovery_hashes FROM mfa_enrollments WHERE username = ?`, username).Scan(&pending, &raw)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("consume mfa recovery code: %w", err)
	}
	if pending != 0 {
		return false, nil
	}
	var hashes []string
	if err := json.Unmarshal([]byte(raw), &hashes); err != nil {
		return false, fmt.Errorf("parse mfa recovery hashes: %w", err)
	}
	idx := -1
	for i, h := range hashes {
		if h == hash {
			idx = i
			break
		}
	}
	if idx < 0 {
		return false, nil
	}
	hashes = append(hashes[:idx], hashes[idx+1:]...)
	for i, h := range hashes {
		if auth.IsLegacyRecoveryHash(h) {
			hashes[i] = auth.UpgradeLegacyRecoveryHash(masterKey, h)
		}
	}
	if hashes == nil {
		hashes = []string{}
	}
	next, err := json.Marshal(hashes)
	if err != nil {
		return false, fmt.Errorf("encode mfa recovery hashes: %w", err)
	}
	if _, err := tx.ExecContext(ctx, `UPDATE mfa_enrollments SET recovery_hashes = ? WHERE username = ? AND pending = 0`,
		string(next), username); err != nil {
		return false, fmt.Errorf("consume mfa recovery code: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("consume mfa recovery code: %w", err)
	}
	return true, nil
}
