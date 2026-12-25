package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"
)

// IntegritySeal is one sealed closed UTC hour of an instance's stored events.
type IntegritySeal struct {
	ID          int64
	InstanceID  string
	PeriodStart time.Time
	PeriodEnd   time.Time
	EventCount  int64
	PrevHash    string
	Hash        string
	CreatedAt   time.Time
}

type sealScanner interface {
	Scan(dest ...any) error
}

func scanIntegritySeal(sc sealScanner) (IntegritySeal, error) {
	var s IntegritySeal
	var start, end, created string
	if err := sc.Scan(&s.ID, &s.InstanceID, &start, &end, &s.EventCount, &s.PrevHash, &s.Hash, &created); err != nil {
		return IntegritySeal{}, err
	}
	var err error
	if s.PeriodStart, err = time.Parse(timeLayout, start); err != nil {
		return IntegritySeal{}, fmt.Errorf("parse period_start: %w", err)
	}
	if s.PeriodEnd, err = time.Parse(timeLayout, end); err != nil {
		return IntegritySeal{}, fmt.Errorf("parse period_end: %w", err)
	}
	if s.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return IntegritySeal{}, fmt.Errorf("parse created_at: %w", err)
	}
	return s, nil
}

// ListIntegrityInstances returns the instances that have stored events.
func (s *Store) ListIntegrityInstances(ctx context.Context) ([]string, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT DISTINCT instance_id FROM audit_events ORDER BY instance_id`)
	if err != nil {
		return nil, fmt.Errorf("list instances with events: %w", err)
	}
	defer rows.Close()
	out := []string{}
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, fmt.Errorf("scan instance: %w", err)
		}
		out = append(out, id)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate instances: %w", err)
	}
	return out, nil
}

// LatestIntegritySeal returns the seal with the greatest period_start of the
// instance, or nil when it has none.
func (s *Store) LatestIntegritySeal(ctx context.Context, instanceID string) (*IntegritySeal, error) {
	row := s.db.QueryRowContext(ctx, `SELECT id, instance_id, period_start, period_end, event_count,
		prev_hash, hash, created_at FROM integrity_seals
		WHERE instance_id = ? ORDER BY period_start DESC LIMIT 1`, instanceID)
	seal, err := scanIntegritySeal(row)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	if err != nil {
		return nil, fmt.Errorf("latest integrity seal of instance %s: %w", instanceID, err)
	}
	return &seal, nil
}

// MissingIntegrityHours returns the UTC hours with stored events of the
// instance in [from, to) that do not have a seal yet, ascending. limit <= 0
// means no limit.
func (s *Store) MissingIntegrityHours(ctx context.Context, instanceID string, from, to time.Time, limit int) ([]time.Time, error) {
	q := `SELECT DISTINCT substr(e.received_at, 1, 13)
		FROM audit_events e
		WHERE e.instance_id = ? AND e.received_at >= ? AND e.received_at < ?
		AND NOT EXISTS (SELECT 1 FROM integrity_seals s
			WHERE s.instance_id = e.instance_id
			AND s.period_start = substr(e.received_at, 1, 13) || ':00:00.000000000Z')
		ORDER BY 1`
	args := []any{instanceID, from.UTC().Format(timeLayout), to.UTC().Format(timeLayout)}
	if limit > 0 {
		q += ` LIMIT ?`
		args = append(args, limit)
	}
	rows, err := s.db.QueryContext(ctx, q, args...)
	if err != nil {
		return nil, fmt.Errorf("missing integrity hours of instance %s: %w", instanceID, err)
	}
	defer rows.Close()
	out := []time.Time{}
	for rows.Next() {
		var h string
		if err := rows.Scan(&h); err != nil {
			return nil, fmt.Errorf("scan integrity hour: %w", err)
		}
		t, err := time.Parse(timeLayout, h+":00:00.000000000Z")
		if err != nil {
			return nil, fmt.Errorf("parse integrity hour %q: %w", h, err)
		}
		out = append(out, t)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate integrity hours: %w", err)
	}
	return out, nil
}

// EventsForPeriod returns the instance's stored events received in [start, end)
// ordered by sequence_no ascending.
func (s *Store) EventsForPeriod(ctx context.Context, instanceID string, start, end time.Time) ([]Event, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, sequence_no, received_at, occurred_at, instance_id,
		database_name, category, action, principal, success, raw
		FROM audit_events
		WHERE instance_id = ? AND received_at >= ? AND received_at < ?
		ORDER BY sequence_no ASC`, instanceID, start.UTC().Format(timeLayout), end.UTC().Format(timeLayout))
	if err != nil {
		return nil, fmt.Errorf("events for period of instance %s: %w", instanceID, err)
	}
	defer rows.Close()
	out := []Event{}
	for rows.Next() {
		var e Event
		var seq int64
		var rec, occ string
		var db sql.NullString
		if err := rows.Scan(&e.ID, &seq, &rec, &occ, &e.InstanceID, &db, &e.Category, &e.Action,
			&e.Principal, &e.Success, &e.Raw); err != nil {
			return nil, fmt.Errorf("scan period event: %w", err)
		}
		e.SequenceNo = uint64(seq)
		if db.Valid {
			e.DatabaseName = &db.String
		}
		if e.ReceivedAt, err = time.Parse(timeLayout, rec); err != nil {
			return nil, fmt.Errorf("parse received_at of event %s: %w", e.ID, err)
		}
		if e.OccurredAt, err = time.Parse(timeLayout, occ); err != nil {
			return nil, fmt.Errorf("parse occurred_at of event %s: %w", e.ID, err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate period events: %w", err)
	}
	return out, nil
}

// ErrIntegritySealConflict reports that a new seal did not chain from the
// instance's latest stored seal (another writer sealed first or prev_hash was
// computed from a stale latest).
var ErrIntegritySealConflict = errors.New("integrity seal chain conflict")

const zeroSealHash = "0000000000000000000000000000000000000000000000000000000000000000"

// InsertIntegritySeal stores seal in one transaction that reads the instance's
// latest seal and inserts only when the period is missing, follows it in
// chronological order and its prev_hash matches the latest hash (32 zero bytes
// for the first seal). Duplicate periods and earlier missing hours are skipped
// (false, nil); a stale prev_hash fails with ErrIntegritySealConflict.
func (s *Store) InsertIntegritySeal(ctx context.Context, seal IntegritySeal) (bool, error) {
	start := seal.PeriodStart.UTC().Format(timeLayout)
	end := seal.PeriodEnd.UTC().Format(timeLayout)
	created := seal.CreatedAt.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return false, fmt.Errorf("insert integrity seal of instance %s: %w", seal.InstanceID, err)
	}
	defer func() { _ = tx.Rollback() }()
	var existing int
	if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM integrity_seals
		WHERE instance_id = ? AND period_start = ? AND period_end = ?`,
		seal.InstanceID, start, end).Scan(&existing); err != nil {
		return false, fmt.Errorf("check integrity seal of instance %s: %w", seal.InstanceID, err)
	}
	if existing > 0 {
		return false, nil
	}
	row := tx.QueryRowContext(ctx, `SELECT id, instance_id, period_start, period_end, event_count,
		prev_hash, hash, created_at FROM integrity_seals
		WHERE instance_id = ? ORDER BY period_start DESC LIMIT 1`, seal.InstanceID)
	latest, err := scanIntegritySeal(row)
	switch {
	case err == sql.ErrNoRows:
		if seal.PrevHash != zeroSealHash {
			return false, fmt.Errorf("integrity seal of instance %s hour %s prev_hash does not start the chain: %w",
				seal.InstanceID, start, ErrIntegritySealConflict)
		}
	case err != nil:
		return false, fmt.Errorf("read latest integrity seal of instance %s: %w", seal.InstanceID, err)
	default:
		if !seal.PeriodStart.UTC().After(latest.PeriodStart) {
			return false, nil
		}
		if seal.PrevHash != latest.Hash {
			return false, fmt.Errorf("integrity seal of instance %s hour %s prev_hash %s does not follow latest %s: %w",
				seal.InstanceID, start, seal.PrevHash, latest.Hash, ErrIntegritySealConflict)
		}
	}
	res, err := tx.ExecContext(ctx, `INSERT INTO integrity_seals
		(instance_id, period_start, period_end, event_count, prev_hash, hash, created_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT (instance_id, period_start, period_end) DO NOTHING`,
		seal.InstanceID, start, end, seal.EventCount, seal.PrevHash, seal.Hash, created)
	if err != nil {
		return false, fmt.Errorf("insert integrity seal of instance %s: %w", seal.InstanceID, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, fmt.Errorf("insert integrity seal of instance %s: %w", seal.InstanceID, err)
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("commit integrity seal of instance %s: %w", seal.InstanceID, err)
	}
	return n == 1, nil
}

// ListIntegritySeals returns seals ordered by instance and period_start. An
// empty instanceID lists every instance; from and to are optional bounds on
// period_start ([from, to)).
func (s *Store) ListIntegritySeals(ctx context.Context, instanceID string, from, to *time.Time) ([]IntegritySeal, error) {
	q := `SELECT id, instance_id, period_start, period_end, event_count, prev_hash, hash, created_at
		FROM integrity_seals`
	var where []string
	var args []any
	if instanceID != "" {
		where = append(where, `instance_id = ?`)
		args = append(args, instanceID)
	}
	if from != nil {
		where = append(where, `period_start >= ?`)
		args = append(args, from.UTC().Format(timeLayout))
	}
	if to != nil {
		where = append(where, `period_start < ?`)
		args = append(args, to.UTC().Format(timeLayout))
	}
	if len(where) > 0 {
		q += ` WHERE ` + strings.Join(where, ` AND `)
	}
	q += ` ORDER BY instance_id, period_start`
	rows, err := s.db.QueryContext(ctx, q, args...)
	if err != nil {
		return nil, fmt.Errorf("list integrity seals: %w", err)
	}
	defer rows.Close()
	out := []IntegritySeal{}
	for rows.Next() {
		seal, err := scanIntegritySeal(rows)
		if err != nil {
			return nil, fmt.Errorf("scan integrity seal: %w", err)
		}
		out = append(out, seal)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate integrity seals: %w", err)
	}
	return out, nil
}
