package api

import (
	"context"
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"errors"
	"net/http"
	"slices"
	"time"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	// orderTTL is how long an agent has to take an order.
	orderTTL = 10 * time.Minute
	// restartCooldown is the minimum time between two restart orders of an agent.
	restartCooldown = 5 * time.Minute
	orderHistory    = 10
)

// OrderStore is the remote action persistence the API needs.
type OrderStore interface {
	GetAgentRuntime(ctx context.Context, agentID string) (store.AgentRuntime, error)
	CreateAgentOrder(ctx context.Context, o store.AgentOrder, restartCooldown time.Duration) error
	ListAgentOrders(ctx context.Context, agentID string, limit int) ([]store.AgentOrder, error)
}

// Reasons an action cannot be ordered, as stable codes and their messages.
const (
	blockRevoked     = "agent_revoked"
	blockOffline     = "agent_offline"
	blockUnsupported = "agent_unsupported"
	blockNoService   = "restart_not_supported"
	blockNoInventory = "inventory_not_supported"
	blockPending     = "order_pending"
	blockTooSoon     = "restart_too_soon"
)

var blockMessages = map[string]string{
	blockRevoked:     "the agent's instance is revoked",
	blockOffline:     "the agent is offline: it cannot receive orders; restart it on its server",
	blockUnsupported: "this agent is too old for remote actions: update the agent first",
	blockNoService:   "the agent does not run as a service: restart it on its server",
	blockNoInventory: "the agent does not read an inventory",
	blockPending:     "an order is already pending for this agent",
	blockTooSoon:     "a restart was requested less than 5 minutes ago",
}

// restartBlockerMessages explain restart_not_supported by what the agent said.
var restartBlockerMessages = map[string]string{
	store.BlockerNotConfigured: "the service manager would not start the agent again (recovery settings missing or incomplete): fix them or restart it on its server",
	store.BlockerUnverified:    "the agent could not verify that its service manager would start it again: restart it on its server",
}

func blockMessage(code string, rt store.AgentRuntime) string {
	if code == blockNoService {
		if msg, ok := restartBlockerMessages[rt.RestartBlocker]; ok {
			return msg
		}
	}
	return blockMessages[code]
}

type orderResponse struct {
	ID             string  `json:"id"`
	Action         string  `json:"action"`
	State          string  `json:"state"`
	RequestedBy    string  `json:"requested_by"`
	RequestedAt    string  `json:"requested_at"`
	ExpiresAt      string  `json:"expires_at"`
	ReceivedAt     *string `json:"received_at"`
	CompletedAt    *string `json:"completed_at"`
	AgentStartedAt *string `json:"agent_started_at"`
}

type actionAvailability struct {
	Available      bool   `json:"available"`
	Code           string `json:"code"`
	Message        string `json:"message"`
	RestartBlocker string `json:"restart_blocker,omitempty"`
}

type agentOrdersResponse struct {
	AgentID        string                        `json:"agent_id"`
	StartedAt      *string                       `json:"started_at"`
	Actions        map[string]actionAvailability `json:"actions"`
	ManualCommands []factory.ManualCommand       `json:"manual_commands"`
	Orders         []orderResponse               `json:"orders"`
}

func toOrderResponse(o store.AgentOrder, now time.Time) orderResponse {
	return orderResponse{
		ID: o.ID, Action: o.Action, State: o.State(now), RequestedBy: o.RequestedBy,
		RequestedAt: formatTime(o.CreatedAt), ExpiresAt: formatTime(o.ExpiresAt),
		ReceivedAt: formatTimePtr(o.ReceivedAt), CompletedAt: formatTimePtr(completedAt(o)),
		AgentStartedAt: formatTimePtr(o.AgentStartedAt),
	}
}

// completedAt is when the order ended: done, cancelled or found not possible.
func completedAt(o store.AgentOrder) time.Time {
	if !o.DoneAt.IsZero() {
		return o.DoneAt
	}
	return o.ClosedAt
}

// orderBlock returns why action cannot be ordered now, or "".
func orderBlock(a store.Agent, rt store.AgentRuntime, orders []store.AgentOrder, action string, now time.Time) string {
	switch {
	case !a.RevokedAt.IsZero():
		return blockRevoked
	case !isAgentOnline(a.LastSeenAt, now):
		return blockOffline
	case len(rt.SupportedActions) == 0 && rt.RestartBlocker == "":
		return blockUnsupported
	case !slices.Contains(rt.SupportedActions, action):
		if action == store.ActionRestart {
			return blockNoService
		}
		return blockNoInventory
	}
	for _, o := range orders {
		// A restart does not wait for an inventory read: it cancels it.
		if o.Pending(now) && (action != store.ActionRestart || o.Action != store.ActionReadInventory) {
			return blockPending
		}
		if action == store.ActionRestart && o.Action == action && now.Sub(o.CreatedAt) < restartCooldown {
			return blockTooSoon
		}
	}
	return ""
}

func restartBlocker(code string, rt store.AgentRuntime) string {
	if code == blockNoService {
		return rt.RestartBlocker
	}
	return ""
}

func writeOrderBlock(w http.ResponseWriter, code, message string, commands []factory.ManualCommand, blocker string) {
	status := http.StatusConflict
	if code == blockTooSoon {
		status = http.StatusTooManyRequests
	}
	body := map[string]any{"error": message, "code": code, "manual_commands": commands}
	if blocker != "" {
		body["restart_blocker"] = blocker
	}
	writeJSON(w, status, body)
}

// findAgent returns the agent with its revocation, which only ListAgents carries.
func (s *server) findAgent(ctx context.Context, id string) (store.Agent, error) {
	agents, err := s.store.ListAgents(ctx)
	if err != nil {
		return store.Agent{}, err
	}
	for _, a := range agents {
		if a.ID == id {
			return a, nil
		}
	}
	return store.Agent{}, sql.ErrNoRows
}

// handleAgentOrders serves GET (any role) and POST (admin) on
// /api/agents/{id}/orders.
func (s *server) handleAgentOrders(w http.ResponseWriter, r *http.Request, id string) {
	if r.Method != http.MethodGet && r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodGet+", "+http.MethodPost)
		return
	}
	var req struct {
		Action string `json:"action"`
	}
	if r.Method == http.MethodPost {
		if !decodeJSONBody(w, r, &req) {
			return
		}
		if req.Action != store.ActionRestart && req.Action != store.ActionReadInventory {
			writeCodedError(w, http.StatusBadRequest, "action must be restart or read_inventory", "invalid_action")
			return
		}
	}
	ctx := r.Context()
	a, err := s.findAgent(ctx, id)
	if errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "agent not found")
		return
	}
	if err != nil {
		s.internalError(w, "get agent failed", err, "agent_id", id)
		return
	}
	rt, err := s.store.GetAgentRuntime(ctx, id)
	if err != nil {
		s.internalError(w, "get agent runtime failed", err, "agent_id", id)
		return
	}
	orders, err := s.store.ListAgentOrders(ctx, id, orderHistory)
	if err != nil {
		s.internalError(w, "list agent orders failed", err, "agent_id", id)
		return
	}
	now := s.now().UTC()
	commands := factory.RestartCommands(a.InstanceID, rt.OS)
	if r.Method == http.MethodGet {
		resp := agentOrdersResponse{AgentID: id, StartedAt: formatTimePtr(rt.StartedAt),
			Actions: map[string]actionAvailability{}, ManualCommands: commands, Orders: []orderResponse{}}
		for _, action := range []string{store.ActionRestart, store.ActionReadInventory} {
			code := orderBlock(a, rt, orders, action, now)
			resp.Actions[action] = actionAvailability{Available: code == "", Code: code,
				Message: blockMessage(code, rt), RestartBlocker: restartBlocker(code, rt)}
		}
		for _, o := range orders {
			resp.Orders = append(resp.Orders, toOrderResponse(o, now))
		}
		writeJSON(w, http.StatusOK, resp)
		return
	}
	if code := orderBlock(a, rt, orders, req.Action, now); code != "" {
		writeOrderBlock(w, code, blockMessage(code, rt), commands, restartBlocker(code, rt))
		return
	}
	random := make([]byte, 16)
	if _, err := rand.Read(random); err != nil {
		s.internalError(w, "generate order id failed", err, "agent_id", id)
		return
	}
	o := store.AgentOrder{ID: hex.EncodeToString(random), AgentID: id, Action: req.Action,
		RequestedBy: actorName(r), CreatedAt: now, ExpiresAt: now.Add(orderTTL)}
	switch err := s.store.CreateAgentOrder(ctx, o, restartCooldown); {
	case errors.Is(err, store.ErrOrderPending):
		writeOrderBlock(w, blockPending, blockMessages[blockPending], commands, "")
	case errors.Is(err, store.ErrRestartTooSoon):
		writeOrderBlock(w, blockTooSoon, blockMessages[blockTooSoon], commands, "")
	case err != nil:
		s.internalError(w, "create agent order failed", err, "agent_id", id)
	default:
		s.publish("agent.status", map[string]any{
			"agent_id": id, "instance_id": a.InstanceID, "status": "online",
			"order_state": "requested", "order_id": o.ID,
		})
		s.log.Info("agent order requested", "agent_id", id, "action", o.Action, "order_id", o.ID, "requested_by", o.RequestedBy)
		writeJSON(w, http.StatusAccepted, toOrderResponse(o, now))
	}
}
