package api

import (
	"database/sql"
	"errors"
	"net/http"
	"strings"

	"github.com/sqlaudit/control-plane/internal/version"
)

// agentUpdateResponse is POST /api/agents/{id}/update.
type agentUpdateResponse struct {
	AgentID       string `json:"agent_id"`
	TargetVersion string `json:"target_version"`
}

// handleAgentSub serves /api/agents/{id}/orders (see agent_orders.go) and POST
// and DELETE /api/agents/{id}/update: it sets or clears the update target the
// agent receives on its next heartbeat.
func (s *server) handleAgentSub(w http.ResponseWriter, r *http.Request) {
	id, action, ok := strings.Cut(strings.TrimPrefix(r.URL.Path, "/api/agents/"), "/")
	if ok && id != "" && action == "orders" {
		s.handleAgentOrders(w, r, id)
		return
	}
	if !ok || id == "" || action != "update" {
		s.handleNotFound(w, r)
		return
	}
	ctx := r.Context()
	switch r.Method {
	case http.MethodPost:
		a, err := s.store.GetAgent(ctx, id)
		if errors.Is(err, sql.ErrNoRows) {
			writeError(w, http.StatusNotFound, "agent not found")
			return
		}
		if err != nil {
			s.internalError(w, "get agent failed", err, "agent_id", id)
			return
		}
		served := ""
		if s.servedVersion != nil {
			served = s.servedVersion(ctx)
		}
		if !version.StrictlyNewer(served, a.Version) {
			writeError(w, http.StatusConflict, "agent is up to date")
			return
		}
		if err := s.store.SetAgentUpdateTarget(ctx, id, served); err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				writeError(w, http.StatusNotFound, "agent not found")
				return
			}
			s.internalError(w, "set agent update target failed", err, "agent_id", id)
			return
		}
		writeJSON(w, http.StatusAccepted, agentUpdateResponse{AgentID: id, TargetVersion: served})
	case http.MethodDelete:
		if err := s.store.ClearAgentUpdateTarget(ctx, id); err != nil {
			s.internalError(w, "clear agent update target failed", err, "agent_id", id)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	default:
		methodNotAllowed(w, http.MethodPost+", "+http.MethodDelete)
	}
}
