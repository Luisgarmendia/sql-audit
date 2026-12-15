package rules

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// webhookTimeout bounds one webhook delivery.
const webhookTimeout = 5 * time.Second

// Notification describes an incident that just opened.
type Notification struct {
	Rule       store.AlarmRule
	GroupKey   string
	EventCount int
	OpenedAt   time.Time
}

// Notifier delivers a notification for a newly opened incident.
type Notifier interface {
	Notify(ctx context.Context, n Notification) error
}

// LogNotifier writes the notification to the structured log.
type LogNotifier struct{ Logger *slog.Logger }

// Notify implements Notifier.
func (l LogNotifier) Notify(ctx context.Context, n Notification) error {
	lg := l.Logger
	if lg == nil {
		lg = slog.Default()
	}
	lg.WarnContext(ctx, "alarm incident opened", "rule", n.Rule.Name, "group_key", n.GroupKey,
		"event_count", n.EventCount, "opened_at", n.OpenedAt.UTC().Format(time.RFC3339))
	return nil
}

// WebhookNotifier POSTs a JSON payload to the rule's notify_target URL.
type WebhookNotifier struct{ Client *http.Client }

// NewWebhookNotifier returns a notifier with the 5s delivery timeout.
func NewWebhookNotifier() *WebhookNotifier {
	return &WebhookNotifier{Client: &http.Client{Timeout: webhookTimeout}}
}

type webhookPayload struct {
	Rule       string `json:"rule"`
	GroupKey   string `json:"group_key"`
	EventCount int    `json:"event_count"`
	OpenedAt   string `json:"opened_at"`
}

// Notify implements Notifier.
func (w *WebhookNotifier) Notify(ctx context.Context, n Notification) error {
	target := n.Rule.NotifyTarget
	if !strings.HasPrefix(target, "http://") && !strings.HasPrefix(target, "https://") {
		return fmt.Errorf("webhook target must be an http or https URL")
	}
	body, err := json.Marshal(webhookPayload{Rule: n.Rule.Name, GroupKey: n.GroupKey,
		EventCount: n.EventCount, OpenedAt: n.OpenedAt.UTC().Format(time.RFC3339)})
	if err != nil {
		return fmt.Errorf("encode webhook payload: %w", err)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, target, bytes.NewReader(body))
	if err != nil {
		return fmt.Errorf("build webhook request: %w", err)
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := w.Client.Do(req)
	if err != nil {
		return fmt.Errorf("post webhook: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode > 299 {
		return fmt.Errorf("post webhook: status %d", resp.StatusCode)
	}
	return nil
}

// DefaultNotifiers maps the v1 channels to their notifiers.
func DefaultNotifiers() map[string]Notifier {
	return map[string]Notifier{"log": LogNotifier{}, "webhook": NewWebhookNotifier()}
}
