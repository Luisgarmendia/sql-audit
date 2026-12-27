package api

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

const (
	defaultStreamHeartbeat = 20 * time.Second
	streamRetryMillis      = 3000
	streamMaxDrain         = 1024
)

// WithEventHub shares the process event hub used by the SSE stream and the
// mutation publish hooks.
func WithEventHub(h *stream.Hub) Option {
	return func(o *handlerOptions) { o.hub = h }
}

// WithStreamHeartbeat overrides the SSE ping interval; tests use a short one.
func WithStreamHeartbeat(d time.Duration) Option {
	return func(o *handlerOptions) {
		if d > 0 {
			o.streamHeartbeat = d
		}
	}
}

func (s *server) publish(eventType string, data map[string]any) {
	if s == nil || s.hub == nil {
		return
	}
	s.hub.Publish(eventType, data)
}

func (s *server) publishSettings(scope string) {
	s.publish("settings.changed", map[string]any{"scope": scope})
}

func (s *server) publishSecurity(scope, action string) {
	s.publish("security.changed", map[string]any{"scope": scope, "action": action})
}

func (s *server) publishIncident(eventType string, inc store.Incident, ruleName, status string, eventCount int) {
	s.publish(eventType, map[string]any{
		"incident_id": inc.ID,
		"rule_id":     inc.RuleID,
		"rule_name":   ruleName,
		"status":      incidentStatusName(status),
		"event_count": eventCount,
	})
}

func (s *server) publishIncidentState(ctx context.Context, eventType, incidentID string) {
	inc, err := s.store.GetIncident(ctx, incidentID)
	if err != nil {
		s.log.Warn("publish incident event failed", "incident_id", incidentID, "error", err)
		return
	}
	name := ""
	if rule, err := s.store.GetRule(ctx, inc.RuleID); err == nil {
		name = rule.Name
	}
	s.publishIncident(eventType, inc, name, inc.Status, inc.EventCount)
}

type streamEnvelope struct {
	ID   uint64         `json:"id"`
	Type string         `json:"type"`
	TS   string         `json:"ts"`
	Data map[string]any `json:"data"`
}

type streamReady struct {
	ID uint64 `json:"id"`
	TS string `json:"ts"`
}

// handleStream serves GET /api/stream: Server-Sent Events carrying the
// contract envelope, ready on connect, resync on replay/overflow and ping
// comments while idle.
func (s *server) handleStream(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	topics := strings.Split(q.Get("topics"), ",")
	rawLast := strings.TrimSpace(r.Header.Get("Last-Event-ID"))
	if rawLast == "" {
		rawLast = strings.TrimSpace(q.Get("last_event_id"))
	}
	var lastID uint64
	hasLast := rawLast != ""
	invalidLast := false
	if hasLast {
		n, err := strconv.ParseUint(rawLast, 10, 64)
		if err != nil {
			invalidLast = true
		} else {
			lastID = n
		}
	}
	subscription, err := s.hub.Subscribe(stream.SubscribeOptions{
		Topics: topics, LastEventID: lastID, HasLastEventID: hasLast && !invalidLast,
	})
	if errors.Is(err, stream.ErrTooManySubscribers) {
		writeError(w, http.StatusServiceUnavailable, "too many stream subscribers")
		return
	}
	if err != nil {
		writeError(w, http.StatusServiceUnavailable, "event stream unavailable")
		return
	}
	defer s.hub.Unsubscribe(subscription.Sub)
	if invalidLast {
		subscription.ResyncReason = stream.ResyncLastEventIDExpired
	}

	h := w.Header()
	h.Set("Content-Type", "text/event-stream; charset=utf-8")
	h.Set("Cache-Control", "no-cache, no-transform")
	h.Set("Connection", "keep-alive")
	h.Set("X-Accel-Buffering", "no")
	w.WriteHeader(http.StatusOK)

	rc := http.NewResponseController(w)
	_ = rc.SetWriteDeadline(time.Time{})
	writeRaw := func(raw string) error {
		if _, err := io.WriteString(w, raw); err != nil {
			return err
		}
		if err := rc.Flush(); err != nil && !errors.Is(err, http.ErrNotSupported) {
			return err
		}
		return nil
	}
	writeEvent := func(ev stream.Event) error {
		data := ev.Data
		if data == nil {
			data = map[string]any{}
		}
		env := streamEnvelope{
			ID: ev.ID, Type: ev.Type, TS: ev.TS.UTC().Format(time.RFC3339), Data: data,
		}
		raw, err := json.Marshal(env)
		if err != nil {
			return err
		}
		return writeRaw(fmt.Sprintf("id: %d\nevent: %s\ndata: %s\n\n", ev.ID, ev.Type, raw))
	}
	writeResync := func(reason string) error {
		id := s.hub.Head()
		env := streamEnvelope{
			ID: id, Type: "resync", TS: s.hub.Now().UTC().Format(time.RFC3339),
			Data: map[string]any{"reason": reason},
		}
		raw, err := json.Marshal(env)
		if err != nil {
			return err
		}
		return writeRaw(fmt.Sprintf("id: %d\nevent: resync\ndata: %s\n\n", id, raw))
	}

	readyJSON, err := json.Marshal(streamReady{
		ID: subscription.Head, TS: s.hub.Now().UTC().Format(time.RFC3339),
	})
	if err != nil {
		return
	}
	if err := writeRaw(fmt.Sprintf("retry: %d\nevent: ready\ndata: %s\n\n", streamRetryMillis, readyJSON)); err != nil {
		return
	}
	if subscription.ResyncReason != "" {
		if err := writeResync(subscription.ResyncReason); err != nil {
			return
		}
	}
	for _, ev := range subscription.Replay {
		if err := writeEvent(ev); err != nil {
			return
		}
	}

	sub := subscription.Sub
	ping := time.NewTicker(s.streamHeartbeat)
	defer ping.Stop()
	for {
		if sub.Overflowed() {
			for n := 0; n < streamMaxDrain; n++ {
				select {
				case <-sub.Events():
					continue
				default:
				}
				break
			}
			sub.ClearOverflow()
			if err := writeResync(stream.ResyncSlowConsumer); err != nil {
				return
			}
			continue
		}
		select {
		case <-r.Context().Done():
			return
		case <-sub.Done():
			return
		case <-sub.OverflowSignal():
			continue
		case ev := <-sub.Events():
			if err := writeEvent(ev); err != nil {
				return
			}
		case <-ping.C:
			if err := writeRaw(": ping\n\n"); err != nil {
				return
			}
		}
	}
}
