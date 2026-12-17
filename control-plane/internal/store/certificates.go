package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// Certificate kinds recorded in the registry.
const (
	CertKindClient = "client"
	CertKindServer = "server"
)

// IssuedCert is one registry entry: a certificate the CA issued. Identity is
// the instance id for client certificates and the comma-joined SANs for the
// server certificate. RevokedAt is zero while the certificate is not revoked.
type IssuedCert struct {
	Serial        string
	Kind          string
	Identity      string
	NotBefore     time.Time
	NotAfter      time.Time
	IssuedAt      time.Time
	RevokedAt     time.Time
	RevokedReason string
}

// CertStatus is what the ingest path needs to know about a presented client
// certificate. Known reports whether its serial is in the registry; Revoked is
// the registry state of that serial. IdentityRevoked is only filled for an
// unknown serial: the instance the certificate names was ever revoked (sticky:
// issuing a fresh certificate does not clear it).
type CertStatus struct {
	Known           bool
	Revoked         bool
	IdentityRevoked bool
}

// RecordCertificate stores an issued certificate. Recording a client
// certificate also clears the revoked state of its instance (the older serials
// stay revoked): issuing a fresh certificate is how an admin re-enables an
// agent. Both happen in one transaction. It never clears legacy_revoked_at, so
// unregistered certificates of a once-revoked identity stay rejected.
func (s *Store) RecordCertificate(ctx context.Context, c IssuedCert) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("record certificate %s: %w", c.Serial, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `INSERT INTO issued_certificates
		(serial, kind, identity, not_before, not_after, issued_at) VALUES (?, ?, ?, ?, ?, ?)`,
		c.Serial, c.Kind, c.Identity, c.NotBefore.UTC().Format(timeLayout),
		c.NotAfter.UTC().Format(timeLayout), c.IssuedAt.UTC().Format(timeLayout)); err != nil {
		return fmt.Errorf("record certificate %s: %w", c.Serial, err)
	}
	if c.Kind == CertKindClient {
		if _, err := tx.ExecContext(ctx, `UPDATE instances SET revoked_at = NULL, revoked_reason = NULL
			WHERE id = ? AND revoked_at IS NOT NULL`, c.Identity); err != nil {
			return fmt.Errorf("clear revoked state of instance %s: %w", c.Identity, err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("record certificate %s: %w", c.Serial, err)
	}
	return nil
}

// CertificateStatus looks up a client certificate for the per-RPC revocation
// check: at most two primary-key lookups (registry by serial, then, for an
// unknown serial only, the instance), so it needs no cache and a revocation
// takes effect on the very next call.
func (s *Store) CertificateStatus(ctx context.Context, serial, identity string) (CertStatus, error) {
	var revoked sql.NullString
	err := s.db.QueryRowContext(ctx, `SELECT revoked_at FROM issued_certificates WHERE serial = ?`, serial).Scan(&revoked)
	if err == nil {
		return CertStatus{Known: true, Revoked: revoked.Valid}, nil
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return CertStatus{}, fmt.Errorf("look up certificate %s: %w", serial, err)
	}
	err = s.db.QueryRowContext(ctx, `SELECT legacy_revoked_at FROM instances WHERE id = ?`, identity).Scan(&revoked)
	if errors.Is(err, sql.ErrNoRows) {
		return CertStatus{}, nil
	}
	if err != nil {
		return CertStatus{}, fmt.Errorf("look up instance %s: %w", identity, err)
	}
	return CertStatus{IdentityRevoked: revoked.Valid}, nil
}

// RevokeInstance marks the instance revoked and revokes every one of its
// not-yet-revoked client certificates, in one transaction. An already revoked
// instance keeps its original time and reason. It returns an error wrapping
// sql.ErrNoRows when the instance does not exist.
func (s *Store) RevokeInstance(ctx context.Context, instanceID, reason string, now time.Time) error {
	ts := now.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("revoke instance %s: %w", instanceID, err)
	}
	defer func() { _ = tx.Rollback() }()
	var existing string
	if err := tx.QueryRowContext(ctx, `SELECT id FROM instances WHERE id = ?`, instanceID).Scan(&existing); err != nil {
		return fmt.Errorf("revoke instance %s: %w", instanceID, err)
	}
	if _, err := tx.ExecContext(ctx, `UPDATE instances SET revoked_at = ?, revoked_reason = ?
		WHERE id = ? AND revoked_at IS NULL`, ts, reason, instanceID); err != nil {
		return fmt.Errorf("revoke instance %s: %w", instanceID, err)
	}
	if _, err := tx.ExecContext(ctx, `UPDATE instances SET legacy_revoked_at = ?
		WHERE id = ? AND legacy_revoked_at IS NULL`, ts, instanceID); err != nil {
		return fmt.Errorf("revoke legacy certificates of instance %s: %w", instanceID, err)
	}
	if _, err := tx.ExecContext(ctx, `UPDATE issued_certificates SET revoked_at = ?, revoked_reason = ?
		WHERE identity = ? AND kind = ? AND revoked_at IS NULL`, ts, reason, instanceID, CertKindClient); err != nil {
		return fmt.Errorf("revoke certificates of instance %s: %w", instanceID, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("revoke instance %s: %w", instanceID, err)
	}
	return nil
}

// ListCertificates returns the registry entries of identity, newest first.
func (s *Store) ListCertificates(ctx context.Context, identity string) ([]IssuedCert, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT serial, kind, identity, not_before, not_after, issued_at,
		revoked_at, revoked_reason FROM issued_certificates WHERE identity = ?
		ORDER BY issued_at DESC, serial`, identity)
	if err != nil {
		return nil, fmt.Errorf("list certificates of %s: %w", identity, err)
	}
	defer rows.Close()
	var out []IssuedCert
	for rows.Next() {
		var c IssuedCert
		var nb, na, ia string
		var ra, rr sql.NullString
		if err := rows.Scan(&c.Serial, &c.Kind, &c.Identity, &nb, &na, &ia, &ra, &rr); err != nil {
			return nil, fmt.Errorf("scan certificate: %w", err)
		}
		if c.NotBefore, err = time.Parse(timeLayout, nb); err != nil {
			return nil, fmt.Errorf("parse not_before of certificate %s: %w", c.Serial, err)
		}
		if c.NotAfter, err = time.Parse(timeLayout, na); err != nil {
			return nil, fmt.Errorf("parse not_after of certificate %s: %w", c.Serial, err)
		}
		if c.IssuedAt, err = time.Parse(timeLayout, ia); err != nil {
			return nil, fmt.Errorf("parse issued_at of certificate %s: %w", c.Serial, err)
		}
		if ra.Valid {
			if c.RevokedAt, err = time.Parse(timeLayout, ra.String); err != nil {
				return nil, fmt.Errorf("parse revoked_at of certificate %s: %w", c.Serial, err)
			}
			c.RevokedReason = rr.String
		}
		out = append(out, c)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate certificates: %w", err)
	}
	return out, nil
}
