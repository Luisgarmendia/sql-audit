package rules

import (
	"context"
	"errors"
	"log/slog"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

// Delivery sources, as recorded in the delivery history.
const (
	SourceAlarm  = store.DeliverySourceAlarm
	SourceHealth = store.DeliverySourceHealth
	SourceTest   = store.DeliverySourceTest
	SourceReport = store.DeliverySourceReport

	// ResultSuppressed is the status of a delivery skipped because its channel is disabled.
	ResultSuppressed = store.DeliverySuppressed
)

// DeliveryStore is the persistence a Router needs.
type DeliveryStore interface {
	GetNotificationChannel(ctx context.Context, id string) (store.NotificationChannel, error)
	OpenNotificationChannel(ctx context.Context, masterKey []byte, id string) (store.NotificationChannel, error)
	RecordNotificationDelivery(ctx context.Context, d store.NotificationDelivery) error
	reports.ZoneStore
}

// Outcome counts what happened to one Send, by channel.
type Outcome struct {
	Sent, Failed, Suppressed int
}

// Router is the single place that sends through notification channels and
// records the result: the alarm engine, the health monitor and the channel
// test endpoint all deliver through it, so every attempt chain lands in the
// delivery history exactly once.
//
// Channels are delivered to sequentially, each within the Deliverer's own time
// budget (5s for HTTP channels, up to 25s for email), so a rule with several
// slow channels delays the caller by the sum of their budgets.
type Router struct {
	Store     DeliveryStore
	Deliverer *Deliverer
	MasterKey []byte
	Logger    *slog.Logger
	// Now defaults to time.Now.
	Now func() time.Time
	// Hub receives settings.changed{scope:delivery} after a delivery is recorded.
	Hub *stream.Hub
}

// Send delivers n to every channel in channelIDs. A disabled channel is
// skipped and recorded as suppressed; a channel that no longer exists or
// cannot be opened is recorded as failed. Failures are logged and counted,
// never returned.
func (r *Router) Send(ctx context.Context, source, sourceID string, channelIDs []string, n Notification) Outcome {
	var out Outcome
	n = r.zoned(ctx, n)
	for _, id := range channelIDs {
		switch r.deliver(ctx, source, sourceID, id, n).Status {
		case ResultSent:
			out.Sent++
		case ResultSuppressed:
			out.Suppressed++
		default:
			out.Failed++
		}
	}
	return out
}

// Test delivers n to channel id even when it is disabled, recording a "test"
// delivery. The error is only a lookup failure (store.ErrChannelNotFound or an
// unreadable channel); a failed delivery is a Result with status failed.
func (r *Router) Test(ctx context.Context, id string, n Notification) (Result, error) {
	ch, err := r.Store.OpenNotificationChannel(ctx, r.MasterKey, id)
	if err != nil {
		return Result{}, err
	}
	return r.deliverOpened(ctx, SourceTest, id, ch, r.zoned(ctx, n)), nil
}

// zoned gives n the platform zone, read once per notification. A read error
// is logged and the default zone used: it never holds back a notification.
func (r *Router) zoned(ctx context.Context, n Notification) Notification {
	if n.Lang == "" {
		n.Lang = i18n.FromEnv()
	}
	if n.Location == nil {
		loc, _, err := reports.PlatformLocation(ctx, r.Store, r.logger())
		if err != nil {
			r.logger().WarnContext(ctx, "read time zone failed; using the default", "error", err)
		}
		n.Location = loc
	}
	return n
}

func (r *Router) deliver(ctx context.Context, source, sourceID, id string, n Notification) Result {
	ch, err := r.Store.GetNotificationChannel(ctx, id)
	if err == nil && !ch.Enabled {
		res := Result{Status: ResultSuppressed, Category: "disabled", Message: "channel is disabled"}
		r.record(ctx, source, sourceID, id, res)
		return res
	}
	if err == nil {
		ch, err = r.Store.OpenNotificationChannel(ctx, r.MasterKey, id)
	}
	switch {
	case errors.Is(err, store.ErrChannelNotFound):
		res := Result{Status: ResultFailed, Category: "configuration", Message: "notification channel no longer exists"}
		r.record(ctx, source, sourceID, "", res)
		return res
	case err != nil:
		r.logger().ErrorContext(ctx, "open notification channel failed", "channel_id", id, "source", source)
		res := Result{Status: ResultFailed, Category: "configuration", Message: "notification channel could not be opened"}
		r.record(ctx, source, sourceID, id, res)
		return res
	}
	return r.deliverOpened(ctx, source, sourceID, ch, n)
}

func (r *Router) deliverOpened(ctx context.Context, source, sourceID string, ch store.NotificationChannel, n Notification) Result {
	res, err := r.Deliverer.Deliver(ctx, ch, n)
	if err != nil {
		// The error text may carry server replies; only the safe result is logged.
		r.logger().ErrorContext(ctx, "notify failed", "channel_id", ch.ID, "source", source,
			"category", res.Category, "message", res.Message, "attempts", res.Attempts)
	}
	r.record(ctx, source, sourceID, ch.ID, res)
	return res
}

func (r *Router) record(ctx context.Context, source, sourceID, channelID string, res Result) {
	now := time.Now
	if r.Now != nil {
		now = r.Now
	}
	err := r.Store.RecordNotificationDelivery(ctx, store.NotificationDelivery{
		ChannelID: channelID, Source: source, SourceID: sourceID, Status: res.Status,
		Category: res.Category, Message: res.Message, Attempts: res.Attempts, CreatedAt: now(),
	})
	if err != nil {
		r.logger().ErrorContext(ctx, "record notification delivery failed", "channel_id", channelID, "source", source, "error", err)
		return
	}
	if r.Hub != nil {
		r.Hub.Publish("settings.changed", map[string]any{"scope": "delivery"})
	}
}

func (r *Router) logger() *slog.Logger {
	if r.Logger != nil {
		return r.Logger
	}
	return slog.Default()
}
