package api

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	maxChannelRecipients   = 50
	maxChannelRecipientLen = 254
	maxChannelURLLen       = 2048
)

// NotificationChannelStore is the notification channel persistence the API needs.
type NotificationChannelStore interface {
	CreateNotificationChannel(ctx context.Context, masterKey []byte, ch store.NotificationChannel, now time.Time) (store.NotificationChannel, error)
	GetNotificationChannel(ctx context.Context, id string) (store.NotificationChannel, error)
	OpenNotificationChannel(ctx context.Context, masterKey []byte, id string) (store.NotificationChannel, error)
	ListNotificationChannels(ctx context.Context) ([]store.NotificationChannel, error)
	UpdateNotificationChannel(ctx context.Context, masterKey []byte, id string, ch store.NotificationChannel, now time.Time) (store.NotificationChannel, error)
	SetNotificationChannelEnabled(ctx context.Context, id string, enabled bool, now time.Time) (store.NotificationChannel, error)
	DeleteNotificationChannel(ctx context.Context, id string) error
	EnsureNotificationChannel(ctx context.Context, masterKey []byte, typ, target string, now time.Time) (store.NotificationChannel, bool, error)
	RecordNotificationDelivery(ctx context.Context, d store.NotificationDelivery) error
	ListNotificationDeliveries(ctx context.Context, f store.DeliveryFilter) ([]store.NotificationDelivery, int, error)
}

// channelResponse never carries the URL or its token: url_host and url_set
// are all a client learns about it.
type channelResponse struct {
	ID         string   `json:"id"`
	Name       string   `json:"name"`
	Type       string   `json:"type"`
	Recipients []string `json:"recipients"`
	URLHost    string   `json:"url_host"`
	URLSet     bool     `json:"url_set"`
	Enabled    bool     `json:"enabled"`
	CreatedAt  string   `json:"created_at"`
	UpdatedAt  string   `json:"updated_at"`
}

func toChannelResponse(ch store.NotificationChannel) channelResponse {
	rcpt := ch.Recipients
	if rcpt == nil {
		rcpt = []string{}
	}
	return channelResponse{ID: ch.ID, Name: ch.Name, Type: ch.Type, Recipients: rcpt, URLHost: ch.URLHost,
		URLSet: ch.URLSet, Enabled: ch.Enabled, CreatedAt: formatTime(ch.CreatedAt), UpdatedAt: formatTime(ch.UpdatedAt)}
}

// channelRequest is the body of POST (create) and PUT (replace). On PUT an
// omitted or empty url keeps the stored one. The enabled flag is changed only
// by PATCH; new channels start enabled.
type channelRequest struct {
	Name       string   `json:"name"`
	Type       string   `json:"type"`
	Recipients []string `json:"recipients"`
	URL        string   `json:"url"`
}

// channelFromRequest validates req and returns the store value, or the 400
// message. The store re-checks the per-type shape; this adds the address and
// URL syntax rules.
func channelFromRequest(req channelRequest) (store.NotificationChannel, string) {
	ch := store.NotificationChannel{Name: strings.TrimSpace(req.Name), Type: strings.TrimSpace(req.Type), URL: strings.TrimSpace(req.URL)}
	if n := utf8.RuneCountInString(ch.Name); n < 1 || n > store.MaxChannelNameLen {
		return ch, "name must be 1 to 100 characters"
	}
	switch ch.Type {
	case store.ChannelEmail, store.ChannelWebhook, store.ChannelSlack, store.ChannelTeams:
	default:
		return ch, "type must be email, webhook, slack or teams"
	}
	if len(req.Recipients) > maxChannelRecipients {
		return ch, "recipients must list at most 50 addresses"
	}
	for _, raw := range req.Recipients {
		addr := strings.TrimSpace(raw)
		if len(addr) > maxChannelRecipientLen || strings.Contains(addr, ",") || rules.ValidateEmailTargets(addr) != nil {
			return ch, "recipients must be valid email addresses"
		}
		ch.Recipients = append(ch.Recipients, addr)
	}
	if ch.Type == store.ChannelEmail {
		if len(ch.Recipients) == 0 {
			return ch, "recipients must list at least one email address for email"
		}
		if ch.URL != "" {
			return ch, "url does not apply to email channels"
		}
		return ch, ""
	}
	if len(ch.Recipients) > 0 {
		return ch, "recipients only apply to email channels"
	}
	if ch.URL != "" && (len(ch.URL) > maxChannelURLLen || rules.ValidateHTTPURL(ch.URL) != nil) {
		return ch, "url must be an http or https URL with a host"
	}
	return ch, ""
}

// channelUserResponse is one user of a channel in a 409 answer: a rule (id
// and name) or the health notification (kind only).
type channelUserResponse struct {
	Kind string `json:"kind"`
	ID   string `json:"id,omitempty"`
	Name string `json:"name,omitempty"`
}

func (s *server) channelErr(w http.ResponseWriter, err error, logMsg, id string) {
	var inUse *store.ChannelInUseError
	switch {
	case errors.As(err, &inUse):
		users := make([]channelUserResponse, 0, len(inUse.Users))
		for _, u := range inUse.Users {
			users = append(users, channelUserResponse{Kind: u.Kind, ID: u.ID, Name: u.Name})
		}
		writeJSON(w, http.StatusConflict, map[string]any{
			"error":   "notification channel is in use and cannot be deleted",
			"used_by": users,
		})
	case errors.Is(err, store.ErrChannelNotFound):
		writeError(w, http.StatusNotFound, "notification channel not found")
	case errors.Is(err, store.ErrChannelNameTaken):
		writeError(w, http.StatusConflict, "a notification channel with that name already exists")
	case errors.Is(err, store.ErrInvalidChannel):
		writeError(w, http.StatusBadRequest, err.Error())
	default:
		s.internalError(w, logMsg, err, "channel_id", id)
	}
}

func (s *server) handleNotificationChannels(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		list, err := s.store.ListNotificationChannels(r.Context())
		if err != nil {
			s.internalError(w, "list notification channels failed", err)
			return
		}
		out := make([]channelResponse, 0, len(list))
		for _, ch := range list {
			out = append(out, toChannelResponse(ch))
		}
		writeJSON(w, http.StatusOK, out)
	case http.MethodPost:
		var req channelRequest
		if !decodeJSONBody(w, r, &req) {
			return
		}
		ch, msg := channelFromRequest(req)
		if msg != "" {
			writeError(w, http.StatusBadRequest, msg)
			return
		}
		created, err := s.store.CreateNotificationChannel(r.Context(), s.smtpKey, ch, s.now())
		if err != nil {
			s.channelErr(w, err, "create notification channel failed", "")
			return
		}
		s.publishSettings("channels")
		s.log.Info("notification channel created", "channel_id", created.ID, "type", created.Type)
		writeJSON(w, http.StatusCreated, toChannelResponse(created))
	default:
		methodNotAllowed(w, "GET, POST")
	}
}

func (s *server) handleNotificationChannelByID(w http.ResponseWriter, r *http.Request) {
	rest := strings.TrimPrefix(r.URL.Path, "/api/notification-channels/")
	id, sub, nested := strings.Cut(rest, "/")
	if id == "" || (nested && sub != "test") {
		s.handleNotFound(w, r)
		return
	}
	if nested {
		s.handleNotificationChannelTest(w, r, id)
		return
	}
	switch r.Method {
	case http.MethodGet:
		ch, err := s.store.GetNotificationChannel(r.Context(), id)
		if err != nil {
			s.channelErr(w, err, "get notification channel failed", id)
			return
		}
		writeJSON(w, http.StatusOK, toChannelResponse(ch))
	case http.MethodPut:
		var req channelRequest
		if !decodeJSONBody(w, r, &req) {
			return
		}
		ch, msg := channelFromRequest(req)
		if msg != "" {
			writeError(w, http.StatusBadRequest, msg)
			return
		}
		updated, err := s.store.UpdateNotificationChannel(r.Context(), s.smtpKey, id, ch, s.now())
		if err != nil {
			s.channelErr(w, err, "update notification channel failed", id)
			return
		}
		s.publishSettings("channels")
		s.log.Info("notification channel updated", "channel_id", id)
		writeJSON(w, http.StatusOK, toChannelResponse(updated))
	case http.MethodPatch:
		var req struct {
			Enabled *bool `json:"enabled"`
		}
		if !decodeJSONBody(w, r, &req) {
			return
		}
		if req.Enabled == nil {
			writeError(w, http.StatusBadRequest, "enabled is required")
			return
		}
		updated, err := s.store.SetNotificationChannelEnabled(r.Context(), id, *req.Enabled, s.now())
		if err != nil {
			s.channelErr(w, err, "update notification channel failed", id)
			return
		}
		s.publishSettings("channels")
		s.log.Info("notification channel enabled changed", "channel_id", id, "enabled", *req.Enabled)
		writeJSON(w, http.StatusOK, toChannelResponse(updated))
	case http.MethodDelete:
		if err := s.store.DeleteNotificationChannel(r.Context(), id); err != nil {
			s.channelErr(w, err, "delete notification channel failed", id)
			return
		}
		s.publishSettings("channels")
		s.log.Info("notification channel deleted", "channel_id", id)
		w.WriteHeader(http.StatusNoContent)
	default:
		methodNotAllowed(w, "GET, PUT, PATCH, DELETE")
	}
}

type channelTestResponse struct {
	Status   string `json:"status"`
	Category string `json:"category"`
	Message  string `json:"message"`
}

// handleNotificationChannelTest sends a test message through the same
// delivery path as real notifications. A failed delivery is a 200 with
// status "failed": the request itself worked.
func (s *server) handleNotificationChannelTest(w http.ResponseWriter, r *http.Request, id string) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	ch, err := s.store.GetNotificationChannel(r.Context(), id)
	if err != nil {
		s.channelErr(w, err, "get notification channel failed", id)
		return
	}
	res, err := s.router.Test(r.Context(), id, rules.Notification{
		Rule:     store.AlarmRule{Name: ch.Name},
		OpenedAt: s.now(),
		Subject:  "Test notification",
		Lines:    []string{"Channel: " + ch.Name, "This is a test message from SQL Audit."},
	})
	if err != nil {
		s.channelErr(w, err, "open notification channel failed", id)
		return
	}
	writeJSON(w, http.StatusOK, channelTestResponse{Status: res.Status, Category: res.Category, Message: res.Message})
}
