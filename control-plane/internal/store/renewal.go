package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// ErrRenewalRevoked reports that a certificate renewal was refused because the
// instance, or its legacy unregistered certificates, are revoked.
var ErrRenewalRevoked = errors.New("renewal denied: identity revoked")

// ErrRenewalRateLimited reports that the identity already renewed a client
// certificate within the last 24 hours.
var ErrRenewalRateLimited = errors.New("renewal denied: rate limit exceeded")

const renewalWindow = 24 * time.Hour

// RecordRenewedClientCert records a renewed client certificate in one
// transaction. It refuses revoked instances and legacy-revoked identities
// (ErrRenewalRevoked) and at most one renewal per identity per 24 hours
// (ErrRenewalRateLimited). It never clears instances.revoked_at or the sticky
// legacy revocation; that is reserved for the admin re-prepare path.
func (s *Store) RecordRenewedClientCert(ctx context.Context, c IssuedCert) error {
	if c.Kind != "" && c.Kind != CertKindClient {
		return fmt.Errorf("record renewed certificate %s: kind %q is not %s", c.Serial, c.Kind, CertKindClient)
	}
	conn, err := s.db.Conn(ctx)
	if err != nil {
		return fmt.Errorf("record renewed certificate %s: %w", c.Serial, err)
	}
	defer conn.Close()
	// BEGIN IMMEDIATE takes the write lock up front so concurrent renewals
	// serialize on the rate-limit check instead of racing past each other.
	if _, err := conn.ExecContext(ctx, `BEGIN IMMEDIATE`); err != nil {
		return fmt.Errorf("record renewed certificate %s: begin: %w", c.Serial, err)
	}
	committed := false
	defer func() {
		if !committed {
			_, _ = conn.ExecContext(context.Background(), `ROLLBACK`)
		}
	}()
	var revoked, legacyRevoked sql.NullString
	err = conn.QueryRowContext(ctx, `SELECT revoked_at, legacy_revoked_at FROM instances WHERE id = ?`,
		c.Identity).Scan(&revoked, &legacyRevoked)
	if errors.Is(err, sql.ErrNoRows) {
		return fmt.Errorf("record renewed certificate %s: instance %s: %w", c.Serial, c.Identity, err)
	}
	if err != nil {
		return fmt.Errorf("record renewed certificate %s: check revocation of %s: %w", c.Serial, c.Identity, err)
	}
	if revoked.Valid || legacyRevoked.Valid {
		return fmt.Errorf("record renewed certificate %s: %w", c.Serial, ErrRenewalRevoked)
	}
	cutoff := c.IssuedAt.UTC().Add(-renewalWindow).Format(timeLayout)
	var recent int
	if err := conn.QueryRowContext(ctx, `SELECT COUNT(*) FROM issued_certificates
		WHERE identity = ? AND kind = ? AND issued_at > ?`,
		c.Identity, CertKindClient, cutoff).Scan(&recent); err != nil {
		return fmt.Errorf("record renewed certificate %s: check rate limit of %s: %w", c.Serial, c.Identity, err)
	}
	if recent > 0 {
		return fmt.Errorf("record renewed certificate %s: %w", c.Serial, ErrRenewalRateLimited)
	}
	if _, err := conn.ExecContext(ctx, `INSERT INTO issued_certificates
		(serial, kind, identity, not_before, not_after, issued_at) VALUES (?, ?, ?, ?, ?, ?)`,
		c.Serial, CertKindClient, c.Identity, c.NotBefore.UTC().Format(timeLayout),
		c.NotAfter.UTC().Format(timeLayout), c.IssuedAt.UTC().Format(timeLayout)); err != nil {
		return fmt.Errorf("record renewed certificate %s: %w", c.Serial, err)
	}
	if _, err := conn.ExecContext(ctx, `COMMIT`); err != nil {
		return fmt.Errorf("record renewed certificate %s: commit: %w", c.Serial, err)
	}
	committed = true
	return nil
}
