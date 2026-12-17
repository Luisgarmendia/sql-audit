package store

import (
	"context"
	"database/sql"
	"fmt"
	"time"
)

// AgentStatusOnline is the status stored for an agent that just reported in.
const AgentStatusOnline = "online"

// Agent is a registered agent and its last known status.
type Agent struct {
	ID         string
	InstanceID string
	Version    string
	Status     string
	LastSeenAt time.Time
	// RevokedAt is the revocation time of the agent's instance (ListAgents
	// only); zero when not revoked.
	RevokedAt time.Time
}

// UpsertAgent records that an agent was seen at now: it bootstraps the
// instance row if missing, then inserts or refreshes the agent (status online,
// last_seen_at = now, version). It is idempotent.
func (s *Store) UpsertAgent(ctx context.Context, agentID, instanceID, version string, now time.Time) error {
	ts := now.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("upsert agent %s: %w", agentID, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `INSERT INTO instances (id, name, engine, host, port, created_at)
		VALUES (?, ?, 'unknown', '', 0, ?) ON CONFLICT (id) DO NOTHING`, instanceID, instanceID, ts); err != nil {
		return fmt.Errorf("bootstrap instance %s: %w", instanceID, err)
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO agents (id, instance_id, version, status, last_seen_at, created_at)
		VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET version = excluded.version, status = excluded.status,
		last_seen_at = excluded.last_seen_at`,
		agentID, instanceID, version, AgentStatusOnline, ts, ts); err != nil {
		return fmt.Errorf("upsert agent %s: %w", agentID, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("upsert agent %s: %w", agentID, err)
	}
	return nil
}

// TouchAgent records that an agent was seen at now without changing its
// version: it bootstraps the instance and agent rows if missing (version empty),
// otherwise it only sets status online and last_seen_at = now.
func (s *Store) TouchAgent(ctx context.Context, agentID, instanceID string, now time.Time) error {
	ts := now.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("touch agent %s: %w", agentID, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `INSERT INTO instances (id, name, engine, host, port, created_at)
		VALUES (?, ?, 'unknown', '', 0, ?) ON CONFLICT (id) DO NOTHING`, instanceID, instanceID, ts); err != nil {
		return fmt.Errorf("bootstrap instance %s: %w", instanceID, err)
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO agents (id, instance_id, version, status, last_seen_at, created_at)
		VALUES (?, ?, '', ?, ?, ?)
		ON CONFLICT (id) DO UPDATE SET status = excluded.status, last_seen_at = excluded.last_seen_at`,
		agentID, instanceID, AgentStatusOnline, ts, ts); err != nil {
		return fmt.Errorf("touch agent %s: %w", agentID, err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("touch agent %s: %w", agentID, err)
	}
	return nil
}

// GetAgent returns the agent with the given id, or an error wrapping sql.ErrNoRows.
func (s *Store) GetAgent(ctx context.Context, agentID string) (Agent, error) {
	var a Agent
	var seen sql.NullString
	err := s.db.QueryRowContext(ctx, `SELECT id, instance_id, version, status, last_seen_at
		FROM agents WHERE id = ?`, agentID).Scan(&a.ID, &a.InstanceID, &a.Version, &a.Status, &seen)
	if err != nil {
		return Agent{}, fmt.Errorf("get agent %s: %w", agentID, err)
	}
	if seen.Valid {
		if a.LastSeenAt, err = time.Parse(timeLayout, seen.String); err != nil {
			return Agent{}, fmt.Errorf("parse last_seen_at of agent %s: %w", agentID, err)
		}
	}
	return a, nil
}
