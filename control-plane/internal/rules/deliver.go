package rules

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/textproto"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/netguard"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	// emailBudget bounds one email delivery chain, retries included; each
	// attempt is still bounded by smtpTimeout.
	emailBudget = 25 * time.Second
	// maxResultMessage caps Result.Message.
	maxResultMessage = 200
)

// Delivery result statuses and the category of a successful delivery.
const (
	ResultSent   = "sent"
	ResultFailed = "failed"
	// CategoryOK is the category of a sent notification.
	CategoryOK = "ok"
)

// Result is the outcome of one delivery. Category is a short stable
// classification and Message a bounded text; neither contains the channel URL,
// tokens or server replies, so both are safe to show to API clients and store.
type Result struct {
	Status   string
	Category string
	Message  string
	// Attempts is the number of sends tried; 0 when the channel was
	// misconfigured and nothing was sent.
	Attempts int
}

// configError marks a delivery that cannot work until the configuration is
// fixed. Its text is safe to show.
type configError struct{ err error }

func (e *configError) Error() string { return e.err.Error() }
func (e *configError) Unwrap() error { return e.err }

func configErrorf(format string, args ...any) error {
	return &configError{err: fmt.Errorf(format, args...)}
}

// httpStatusError is a non-2xx answer of a webhook, Slack or Teams endpoint.
type httpStatusError struct {
	op     string
	status int
}

func (e *httpStatusError) Error() string { return fmt.Sprintf("post %s: status %d", e.op, e.status) }

// retryDo runs fn up to webhookMaxAttempts times, sleeping backoff between
// attempts, and stops at the first success, the first permanent error (fn
// reports transient false) or when ctx ends. It returns the attempts made.
func retryDo(ctx context.Context, op string, backoff []time.Duration, fn func(context.Context) (transient bool, err error)) (int, error) {
	if len(backoff) == 0 {
		backoff = defaultWebhookBackoff
	}
	var lastErr error
	for attempt := 0; attempt < webhookMaxAttempts; attempt++ {
		if attempt > 0 {
			if delay := backoff[min(attempt-1, len(backoff)-1)]; delay > 0 {
				t := time.NewTimer(delay)
				select {
				case <-ctx.Done():
					t.Stop()
					return attempt, fmt.Errorf("%s: %w", op, ctx.Err())
				case <-t.C:
				}
			}
		}
		transient, err := fn(ctx)
		if err == nil {
			return attempt + 1, nil
		}
		lastErr = err
		if !transient {
			return attempt + 1, err
		}
	}
	return webhookMaxAttempts, lastErr
}

// smtpTransient reports whether a failed email attempt is worth retrying:
// a temporary 4xx reply or a network-level failure. Permanent 5xx replies,
// authentication and configuration errors are not.
func smtpTransient(ctx context.Context, err error) bool {
	var sent *dataSentError
	if ctx.Err() != nil || errors.As(err, &sent) {
		return false
	}
	var tp *textproto.Error
	if errors.As(err, &tp) {
		return tp.Code >= 400 && tp.Code < 500
	}
	var sf *SMTPFailure
	if errors.As(err, &sf) && sf.Category == "connection failed" {
		return true
	}
	var ne net.Error
	return errors.As(err, &ne)
}

// classify turns a delivery error into the safe Category and Message of a Result.
func classify(err error) (category, message string) {
	var ce *configError
	if errors.As(err, &ce) {
		return "configuration", truncateMessage(ce.Error())
	}
	var hs *httpStatusError
	if errors.As(err, &hs) {
		msg := fmt.Sprintf("endpoint answered HTTP %d", hs.status)
		switch {
		case hs.status == http.StatusTooManyRequests:
			return "rate_limited", msg
		case hs.status >= 500:
			return "http_5xx", msg
		default:
			return "http_4xx", msg
		}
	}
	var sf *SMTPFailure
	if errors.As(err, &sf) {
		var tp *textproto.Error
		code := ""
		if errors.As(err, &tp) {
			code = fmt.Sprintf(" (%d)", tp.Code)
		}
		switch sf.Category {
		case "connection failed":
			return "smtp_connection", "SMTP connection failed"
		case "TLS handshake failed":
			return "smtp_tls", "SMTP TLS handshake failed"
		case "authentication failed":
			return "smtp_auth", "SMTP authentication failed" + code
		default:
			if tp != nil && tp.Code >= 400 && tp.Code < 500 {
				return "smtp_temporary", "SMTP server asked to retry later" + code
			}
			return "smtp_rejected", "SMTP server rejected the sender or recipient" + code
		}
	}
	var ne net.Error
	if errors.Is(err, context.DeadlineExceeded) || (errors.As(err, &ne) && ne.Timeout()) {
		return "timeout", "delivery timed out"
	}
	if errors.As(err, &ne) {
		return "network", "network error"
	}
	return "error", "delivery failed"
}

func truncateMessage(s string) string {
	if utf8.RuneCountInString(s) <= maxResultMessage {
		return s
	}
	return string([]rune(s)[:maxResultMessage])
}

// attemptNotifier is a notifier that also reports how many sends it tried.
type attemptNotifier interface {
	send(ctx context.Context, n Notification) (attempts int, err error)
}

// Deliverer sends a Notification through a notification channel. It is the
// single delivery path of channels: the test endpoint uses it, and alarms and
// audit health notifications are routed through it.
type Deliverer struct {
	// Client is used for webhook, Slack and Teams requests.
	Client *http.Client
	// SMTP is the live SMTP configuration used by email channels.
	SMTP *SMTPSettings
	// Backoff is the wait between attempts; the default is 300ms then 1s.
	Backoff []time.Duration
}

// NewDeliverer returns a Deliverer with the 5s HTTP timeout. smtp may be nil
// when email is not available.
func NewDeliverer(smtp *SMTPSettings) *Deliverer {
	return &Deliverer{Client: netguard.NewClient(webhookTimeout), SMTP: smtp}
}

// Deliver sends n through ch, which must carry its plaintext URL (see
// store.Store.OpenNotificationChannel). The Rule of n only supplies the
// incident text; the target always comes from the channel. Slack, Teams, email
// and webhook sends are retried up to three times on transient errors (network,
// timeouts, HTTP 5xx and, except for webhooks, 429; temporary SMTP 4xx) within
// a total budget (5s for HTTP, 25s for email) and fail fast on permanent ones.
// The Result is always filled; the error, nil on success, is for logs and is
// free of the channel URL.
func (d *Deliverer) Deliver(ctx context.Context, ch store.NotificationChannel, n Notification) (Result, error) {
	n.Rule.NotifyChannel = ch.Type
	var nt attemptNotifier
	switch ch.Type {
	case store.ChannelWebhook:
		n.Rule.NotifyTarget = ch.URL
		nt = &WebhookNotifier{Client: d.Client, Backoff: d.Backoff}
	case store.ChannelSlack:
		n.Rule.NotifyTarget = ch.URL
		nt = &SlackNotifier{Client: d.Client, Backoff: d.Backoff}
	case store.ChannelTeams:
		n.Rule.NotifyTarget = ch.URL
		nt = &TeamsNotifier{Client: d.Client, Backoff: d.Backoff}
	case store.ChannelEmail:
		if len(ch.Recipients) == 0 {
			return failedResult(0, configErrorf("email channel has no recipients"))
		}
		n.Rule.NotifyTarget = strings.Join(ch.Recipients, ",")
		nt = &EmailNotifier{Live: d.SMTP, Backoff: d.Backoff}
	default:
		return failedResult(0, configErrorf("unsupported channel type"))
	}
	attempts, err := nt.send(ctx, n)
	if err != nil {
		return failedResult(attempts, err)
	}
	return Result{Status: ResultSent, Category: CategoryOK, Message: "delivered", Attempts: attempts}, nil
}

func failedResult(attempts int, err error) (Result, error) {
	category, message := classify(err)
	return Result{Status: ResultFailed, Category: category, Message: message, Attempts: attempts}, err
}
