package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"

	"github.com/sqlaudit/control-plane/internal/version"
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
	// UpdateTarget is the version the operator asked this agent to update to;
	// empty when none.
	UpdateTarget string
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
	err := s.db.QueryRowContext(ctx, `SELECT id, instance_id, version, status, last_seen_at, update_target
		FROM agents WHERE id = ?`, agentID).Scan(&a.ID, &a.InstanceID, &a.Version, &a.Status, &seen, &a.UpdateTarget)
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

// SetAgentUpdateTarget records the version the agent should update to. It
// returns an error wrapping sql.ErrNoRows when the agent does not exist.
func (s *Store) SetAgentUpdateTarget(ctx context.Context, agentID, target string) error {
	res, err := s.db.ExecContext(ctx, `UPDATE agents SET update_target = ? WHERE id = ?`, target, agentID)
	if err != nil {
		return fmt.Errorf("set update target of agent %s: %w", agentID, err)
	}
	if n, err := res.RowsAffected(); err == nil && n == 0 {
		return fmt.Errorf("set update target of agent %s: %w", agentID, sql.ErrNoRows)
	}
	return nil
}

// ClearAgentUpdateTarget removes the agent's update target; it is a no-op for
// an agent without one or an unknown agent.
func (s *Store) ClearAgentUpdateTarget(ctx context.Context, agentID string) error {
	if _, err := s.db.ExecContext(ctx, `UPDATE agents SET update_target = '' WHERE id = ?`, agentID); err != nil {
		return fmt.Errorf("clear update target of agent %s: %w", agentID, err)
	}
	return nil
}

// ResolveAgentUpdateTarget returns the agent's update target when the reported
// version is strictly older than it. Otherwise it returns "" and, when a target
// was set, clears it (the agent reached or passed it).
func (s *Store) ResolveAgentUpdateTarget(ctx context.Context, agentID, reportedVersion string) (string, error) {
	var target string
	if err := s.db.QueryRowContext(ctx, `SELECT update_target FROM agents WHERE id = ?`, agentID).Scan(&target); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return "", nil
		}
		return "", fmt.Errorf("read update target of agent %s: %w", agentID, err)
	}
	if target == "" {
		return "", nil
	}
	if version.StrictlyNewer(target, reportedVersion) {
		return target, nil
	}
	if err := s.ClearAgentUpdateTarget(ctx, agentID); err != nil {
		return "", err
	}
	return "", nil
}
