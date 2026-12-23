package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"
)

// The two actions an agent can be ordered to do. There are no others.
const (
	ActionRestart       = "restart"
	ActionReadInventory = "read_inventory"
)

// Why an agent will not exit for a restart or an update.
const (
	BlockerNotAService   = "not_a_service"
	BlockerNotConfigured = "recovery_not_configured"
	BlockerUnverified    = "recovery_unverified"
)

// Order states, derived from the stored timestamps.
const (
	OrderRequested = "requested"
	OrderReceived  = "received"
	OrderDone      = "done"
	OrderExpired   = "expired"
	// Final states of an order that was not carried out.
	OrderNotPossible = "not_possible"
	OrderCancelled   = "cancelled"
)

var (
	// ErrOrderPending is returned when the agent already has a pending order.
	ErrOrderPending = errors.New("an order is already pending for this agent")
	// ErrRestartTooSoon is returned when a restart was requested within the cooldown.
	ErrRestartTooSoon = errors.New("a restart was requested too recently")
)

// AgentOrder is one remote action requested for an agent.
type AgentOrder struct {
	ID          string
	AgentID     string
	Action      string
	RequestedBy string
	CreatedAt   time.Time
	ExpiresAt   time.Time
	// Zero until the agent reported them.
	ReceivedAt     time.Time
	DoneAt         time.Time
	AgentStartedAt time.Time
	// ClosedState is OrderNotPossible or OrderCancelled, with ClosedAt.
	ClosedState string
	ClosedAt    time.Time
}

// Pending reports whether the order is still waiting to be carried out at now.
func (o AgentOrder) Pending(now time.Time) bool {
	st := o.State(now)
	return st == OrderRequested || st == OrderReceived
}

// State is the order state at now.
func (o AgentOrder) State(now time.Time) string {
	switch {
	case !o.DoneAt.IsZero():
		return OrderDone
	case o.ClosedState != "":
		return o.ClosedState
	case !now.Before(o.ExpiresAt):
		return OrderExpired
	case !o.ReceivedAt.IsZero():
		return OrderReceived
	}
	return OrderRequested
}

// AgentRuntime is what the agent's last heartbeat said about itself.
type AgentRuntime struct {
	// SupportedActions is empty for agents that predate remote actions.
	SupportedActions []string
	OS               string
	StartedAt        time.Time
	// RestartBlocker is why the agent will not exit for a restart or an update;
	// empty when it will, or when it does not say (older agent).
	RestartBlocker string
}

// SetAgentRuntime replaces the runtime facts of an agent.
func (s *Store) SetAgentRuntime(ctx context.Context, agentID string, r AgentRuntime) error {
	var started any
	if !r.StartedAt.IsZero() {
		started = r.StartedAt.UTC().Format(timeLayout)
	}
	if _, err := s.db.ExecContext(ctx, `UPDATE agents SET supported_actions = ?, os = ?, started_at = ?,
		restart_blocker = ? WHERE id = ?`,
		strings.Join(r.SupportedActions, ","), r.OS, started, r.RestartBlocker, agentID); err != nil {
		return fmt.Errorf("set runtime of agent %s: %w", agentID, err)
	}
	return nil
}

// GetAgentRuntime returns the runtime facts, or an error wrapping sql.ErrNoRows.
func (s *Store) GetAgentRuntime(ctx context.Context, agentID string) (AgentRuntime, error) {
	var r AgentRuntime
	var actions string
	var started sql.NullString
	if err := s.db.QueryRowContext(ctx, `SELECT supported_actions, os, started_at, restart_blocker
		FROM agents WHERE id = ?`, agentID).Scan(&actions, &r.OS, &started, &r.RestartBlocker); err != nil {
		return AgentRuntime{}, fmt.Errorf("get runtime of agent %s: %w", agentID, err)
	}
	if actions != "" {
		r.SupportedActions = strings.Split(actions, ",")
	}
	var err error
	if r.StartedAt, err = parseOptionalTime(started); err != nil {
		return AgentRuntime{}, fmt.Errorf("parse started_at of agent %s: %w", agentID, err)
	}
	return r, nil
}

func parseOptionalTime(v sql.NullString) (time.Time, error) {
	if !v.Valid {
		return time.Time{}, nil
	}
	return time.Parse(timeLayout, v.String)
}

// CreateAgentOrder stores o unless the agent has a pending order at o.CreatedAt
// (ErrOrderPending) or, for a restart, one was requested within restartCooldown
// (ErrRestartTooSoon). A restart cancels a pending inventory read instead of
// waiting for it. Cancel and insert are one transaction, and the conditions are
// part of the insert, so concurrent requests cannot both pass.
func (s *Store) CreateAgentOrder(ctx context.Context, o AgentOrder, restartCooldown time.Duration) error {
	now := o.CreatedAt.UTC().Format(timeLayout)
	since := o.CreatedAt.Add(-restartCooldown).UTC().Format(timeLayout)
	fail := func(err error) error { return fmt.Errorf("create order for agent %s: %w", o.AgentID, err) }
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fail(err)
	}
	defer func() { _ = tx.Rollback() }()
	if o.Action == ActionRestart {
		if _, err := tx.ExecContext(ctx, `UPDATE agent_orders SET closed_state = ?, closed_at = ?
			WHERE agent_id = ? AND action = ? AND done_at IS NULL AND closed_at IS NULL AND expires_at > ?`,
			OrderCancelled, now, o.AgentID, ActionReadInventory, now); err != nil {
			return fail(err)
		}
	}
	res, err := tx.ExecContext(ctx, `INSERT INTO agent_orders (id, agent_id, action, requested_by, created_at, expires_at)
		SELECT ?, ?, ?, ?, ?, ?
		WHERE NOT EXISTS (SELECT 1 FROM agent_orders
			WHERE agent_id = ? AND done_at IS NULL AND closed_at IS NULL AND expires_at > ?)
		AND (? <> ? OR NOT EXISTS (SELECT 1 FROM agent_orders WHERE agent_id = ? AND action = ? AND created_at > ?))`,
		o.ID, o.AgentID, o.Action, o.RequestedBy, now, o.ExpiresAt.UTC().Format(timeLayout),
		o.AgentID, now,
		o.Action, ActionRestart, o.AgentID, ActionRestart, since)
	if err != nil {
		return fail(err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fail(err)
	}
	if n == 1 {
		if err := tx.Commit(); err != nil {
			return fail(err)
		}
		return nil
	}
	// Refused: the rollback also undoes the cancellation.
	if err := tx.Rollback(); err != nil {
		return fail(err)
	}
	orders, err := s.ListAgentOrders(ctx, o.AgentID, 1)
	if err != nil {
		return err
	}
	if len(orders) == 1 && orders[0].Pending(o.CreatedAt) &&
		(o.Action != ActionRestart || orders[0].Action != ActionReadInventory) {
		return ErrOrderPending
	}
	return ErrRestartTooSoon
}

// ListAgentOrders returns the agent's newest orders first.
func (s *Store) ListAgentOrders(ctx context.Context, agentID string, limit int) ([]AgentOrder, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, agent_id, action, requested_by, created_at, expires_at,
		received_at, done_at, agent_started_at, closed_state, closed_at FROM agent_orders
		WHERE agent_id = ? ORDER BY created_at DESC, closed_state = ? , id LIMIT ?`, agentID, OrderCancelled, limit)
	if err != nil {
		return nil, fmt.Errorf("list orders of agent %s: %w", agentID, err)
	}
	defer rows.Close()
	var out []AgentOrder
	for rows.Next() {
		var o AgentOrder
		var created, expires, received, done, started, closed sql.NullString
		if err := rows.Scan(&o.ID, &o.AgentID, &o.Action, &o.RequestedBy, &created, &expires,
			&received, &done, &started, &o.ClosedState, &closed); err != nil {
			return nil, fmt.Errorf("scan order of agent %s: %w", agentID, err)
		}
		for _, f := range []struct {
			to   *time.Time
			from sql.NullString
		}{{&o.CreatedAt, created}, {&o.ExpiresAt, expires}, {&o.ReceivedAt, received}, {&o.DoneAt, done}, {&o.AgentStartedAt, started}, {&o.ClosedAt, closed}} {
			if *f.to, err = parseOptionalTime(f.from); err != nil {
				return nil, fmt.Errorf("parse order %s: %w", o.ID, err)
			}
		}
		out = append(out, o)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("list orders of agent %s: %w", agentID, err)
	}
	return out, nil
}

// MarkOrderReceived records that the agent took its order. Unknown ids, other
// agents' orders and repeats change nothing.
func (s *Store) MarkOrderReceived(ctx context.Context, agentID, orderID string, now time.Time) error {
	if _, err := s.db.ExecContext(ctx, `UPDATE agent_orders SET received_at = ?
		WHERE id = ? AND agent_id = ? AND received_at IS NULL`,
		now.UTC().Format(timeLayout), orderID, agentID); err != nil {
		return fmt.Errorf("mark order %s received: %w", orderID, err)
	}
	return nil
}

// MarkOrderRefused records that the agent took the order and stayed running.
func (s *Store) MarkOrderRefused(ctx context.Context, agentID, orderID string, now time.Time) error {
	ts := now.UTC().Format(timeLayout)
	if _, err := s.db.ExecContext(ctx, `UPDATE agent_orders SET received_at = COALESCE(received_at, ?),
		closed_state = ?, closed_at = ? WHERE id = ? AND agent_id = ? AND done_at IS NULL AND closed_at IS NULL`,
		ts, OrderNotPossible, ts, orderID, agentID); err != nil {
		return fmt.Errorf("mark order %s not possible: %w", orderID, err)
	}
	return nil
}

// MarkOrderDone records that the agent carried the order out; agentStartedAt is
// the start of the process that says so. Same no-op rules as MarkOrderReceived.
func (s *Store) MarkOrderDone(ctx context.Context, agentID, orderID string, agentStartedAt, now time.Time) error {
	ts := now.UTC().Format(timeLayout)
	var started any
	if !agentStartedAt.IsZero() {
		started = agentStartedAt.UTC().Format(timeLayout)
	}
	if _, err := s.db.ExecContext(ctx, `UPDATE agent_orders SET received_at = COALESCE(received_at, ?), done_at = ?,
		agent_started_at = ? WHERE id = ? AND agent_id = ? AND done_at IS NULL AND closed_at IS NULL`,
		ts, ts, started, orderID, agentID); err != nil {
		return fmt.Errorf("mark order %s done: %w", orderID, err)
	}
	return nil
}
