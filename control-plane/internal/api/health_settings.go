package api

import (
	"context"
	"errors"
	"net/http"
	"strings"

	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

// maxHealthChannels bounds channel_ids of the health notification setting.
const maxHealthChannels = 50

// HealthNotifyStore is the audit health notification settings persistence the API needs.
type HealthNotifyStore interface {
	LoadHealthChannelIDs(ctx context.Context) ([]string, error)
	SaveHealthChannelIDs(ctx context.Context, ids []string) error
}

type healthSettingsResponse struct {
	ChannelIDs []string `json:"channel_ids"`
}

// healthSettingsPutRequest is {channel_ids}; the legacy {channel, target}
// shape is still accepted for one version and converted to a channel.
type healthSettingsPutRequest struct {
	ChannelIDs *[]string `json:"channel_ids"`
	Channel    string    `json:"channel"`
	Target     string    `json:"target"`
}

func (s *server) handleHealthSettings(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		ids, err := s.store.LoadHealthChannelIDs(r.Context())
		if err != nil {
			s.internalError(w, "load health notification settings failed", err)
			return
		}
		writeJSON(w, http.StatusOK, healthSettingsResponse{ChannelIDs: nonNilStrings(ids)})
	case http.MethodPut:
		s.putHealthSettings(w, r)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

func nonNilStrings(in []string) []string {
	if in == nil {
		return []string{}
	}
	return in
}

func (s *server) putHealthSettings(w http.ResponseWriter, r *http.Request) {
	var req healthSettingsPutRequest
	if !decodeStrict(w, r, &req, false) {
		return
	}
	req.Channel, req.Target = strings.TrimSpace(req.Channel), strings.TrimSpace(req.Target)
	var ids []string
	if req.ChannelIDs != nil {
		if req.Channel != "" || req.Target != "" {
			writeError(w, http.StatusBadRequest, "send either channel_ids or the legacy channel and target, not both")
			return
		}
		ids = *req.ChannelIDs
		if len(ids) > maxHealthChannels {
			writeError(w, http.StatusBadRequest, "channel_ids must list at most 50 channels")
			return
		}
	} else {
		var ok bool
		if ids, ok = s.legacyHealthChannels(w, r, req.Channel, req.Target); !ok {
			return
		}
	}
	if err := s.store.SaveHealthChannelIDs(r.Context(), ids); err != nil {
		if errors.Is(err, store.ErrChannelNotFound) {
			writeError(w, http.StatusBadRequest, "channel_ids must reference existing notification channels")
			return
		}
		s.internalError(w, "save health notification settings failed", err)
		return
	}
	s.publishSettings("health")
	s.log.Info("health notification settings updated", "channels", len(ids))
	writeJSON(w, http.StatusOK, healthSettingsResponse{ChannelIDs: nonNilStrings(ids)})
}

// legacyHealthChannels converts the old {channel, target} body to channel ids:
// none clears them; any other channel becomes (or reuses) a channel, through
// the same dedupe as the startup migration. It writes the 400 itself.
func (s *server) legacyHealthChannels(w http.ResponseWriter, r *http.Request, channel, target string) ([]string, bool) {
	switch channel {
	case "none":
		return nil, true
	case "email":
		if err := rules.ValidateEmailTargets(target); err != nil {
			writeError(w, http.StatusBadRequest, "target must be a comma-separated list of valid email addresses")
			return nil, false
		}
	case "webhook", "slack":
		if err := rules.ValidateHTTPURL(target); err != nil {
			writeError(w, http.StatusBadRequest, "target must be an http or https URL")
			return nil, false
		}
	default:
		writeError(w, http.StatusBadRequest, "channel must be none, email, webhook or slack, or send channel_ids")
		return nil, false
	}
	ch, _, err := s.store.EnsureNotificationChannel(r.Context(), s.smtpKey, channel, target, s.now())
	if err != nil {
		s.channelErr(w, err, "convert legacy health notification target failed", "")
		return nil, false
	}
	return []string{ch.ID}, true
}
