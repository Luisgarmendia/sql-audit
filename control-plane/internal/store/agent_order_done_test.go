package store

import (
	"context"
	"testing"
	"time"
)

// A late "done" report does not rewrite an order already closed.
func TestMarkOrderDoneKeepsClosedOrders(t *testing.T) {
	ctx := context.Background()
	s := openPerfStore(t)
	now := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	order := func(id, agent, action string, at time.Time) {
		t.Helper()
		if err := s.CreateAgentOrder(ctx, AgentOrder{ID: id, AgentID: agent, Action: action, RequestedBy: "ana",
			CreatedAt: at, ExpiresAt: at.Add(time.Hour)}, 0); err != nil {
			t.Fatal(err)
		}
	}
	order("refused", "a1", ActionRestart, now)
	if err := s.MarkOrderRefused(ctx, "a1", "refused", now); err != nil {
		t.Fatal(err)
	}
	order("cancelled", "a2", ActionReadInventory, now)
	order("restart", "a2", ActionRestart, now.Add(time.Second)) // cancels it

	for agent, id := range map[string]string{"a1": "refused", "a2": "cancelled"} {
		if err := s.MarkOrderDone(ctx, agent, id, now, now.Add(time.Minute)); err != nil {
			t.Fatal(err)
		}
		var done, closed any
		if err := s.db.QueryRow(`SELECT done_at, closed_state FROM agent_orders WHERE id = ?`, id).Scan(&done, &closed); err != nil {
			t.Fatal(err)
		}
		if done != nil || closed == nil {
			t.Errorf("%s: done_at = %v closed_state = %v", id, done, closed)
		}
	}
	// an open order is still marked
	if err := s.MarkOrderDone(ctx, "a2", "restart", now, now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	var done any
	if err := s.db.QueryRow(`SELECT done_at FROM agent_orders WHERE id = 'restart'`).Scan(&done); err != nil || done == nil {
		t.Errorf("open order done_at = %v, %v", done, err)
	}
}
