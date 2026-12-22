package api

import (
	"context"
	"net/http"
	"strings"

	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

// HealthNotifyStore is the audit health notification settings persistence the API needs.
type HealthNotifyStore interface {
	LoadHealthNotify(ctx context.Context) (store.HealthNotify, error)
	SaveHealthNotify(ctx context.Context, cfg store.HealthNotify) error
}

type healthSettingsResponse struct {
	Channel string `json:"channel"`
	Target  string `json:"target"`
}

type healthSettingsPutRequest struct {
	Channel string `json:"channel"`
	Target  string `json:"target"`
}

func (s *server) handleHealthSettings(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		cfg, err := s.store.LoadHealthNotify(r.Context())
		if err != nil {
			s.internalError(w, "load health notification settings failed", err)
			return
		}
		writeJSON(w, http.StatusOK, healthSettingsResponse{Channel: cfg.Channel, Target: cfg.Target})
	case http.MethodPut:
		s.putHealthSettings(w, r)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

func (s *server) putHealthSettings(w http.ResponseWriter, r *http.Request) {
	var req healthSettingsPutRequest
	if !decodeStrict(w, r, &req, false) {
		return
	}
	next := store.HealthNotify{Channel: strings.TrimSpace(req.Channel), Target: strings.TrimSpace(req.Target)}
	switch next.Channel {
	case "none":
		next.Target = ""
	case "email":
		if err := rules.ValidateEmailTargets(next.Target); err != nil {
			writeError(w, http.StatusBadRequest, "target must be a comma-separated list of valid email addresses")
			return
		}
	case "webhook", "slack":
		if err := rules.ValidateHTTPURL(next.Target); err != nil {
			writeError(w, http.StatusBadRequest, "target must be an http or https URL")
			return
		}
	default:
		writeError(w, http.StatusBadRequest, "channel must be none, email, webhook or slack")
		return
	}
	if err := s.store.SaveHealthNotify(r.Context(), next); err != nil {
		s.internalError(w, "save health notification settings failed", err)
		return
	}
	s.log.Info("health notification settings updated", "channel", next.Channel)
	writeJSON(w, http.StatusOK, healthSettingsResponse{Channel: next.Channel, Target: next.Target})
}
