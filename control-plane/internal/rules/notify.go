package rules

import (
	"bytes"
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/smtp"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	// webhookTimeout bounds one webhook delivery chain, including retries.
	webhookTimeout = 5 * time.Second
	// smtpTimeout bounds one email delivery.
	smtpTimeout = 10 * time.Second
	// webhookMaxAttempts is the number of attempts for webhook delivery.
	webhookMaxAttempts = 3
)

var defaultWebhookBackoff = []time.Duration{300 * time.Millisecond, time.Second}

// Notification describes an incident that just opened.
type Notification struct {
	Rule       store.AlarmRule
	GroupKey   string
	EventCount int
	OpenedAt   time.Time
	// IncidentID identifies the incident that was just opened.
	IncidentID string
	// IncidentURL links to the incident in the console; empty when no public
	// console URL is configured. Custom notifications use it for their console link.
	IncidentURL string
	// Subject and Lines, when Subject is set, replace the incident text with a
	// custom message (audit health changes); the rule only names the channel
	// and target.
	Subject string
	Lines   []string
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
	attrs := []any{"rule", n.Rule.Name, "incident_id", n.IncidentID, "group_key", n.GroupKey,
		"event_count", n.EventCount, "opened_at", n.OpenedAt.UTC().Format(time.RFC3339)}
	if n.IncidentURL != "" {
		attrs = append(attrs, "incident_url", n.IncidentURL)
	}
	lg.WarnContext(ctx, "alarm incident opened", attrs...)
	return nil
}

// WebhookNotifier POSTs a JSON payload to the rule's notify_target URL.
type WebhookNotifier struct {
	Client  *http.Client
	Backoff []time.Duration
}

// NewWebhookNotifier returns a notifier with the 5s delivery timeout.
func NewWebhookNotifier() *WebhookNotifier {
	return &WebhookNotifier{Client: &http.Client{Timeout: webhookTimeout}}
}

type webhookPayload struct {
	Rule        string   `json:"rule"`
	GroupKey    string   `json:"group_key"`
	EventCount  int      `json:"event_count"`
	OpenedAt    string   `json:"opened_at"`
	IncidentID  string   `json:"incident_id"`
	IncidentURL string   `json:"incident_url,omitempty"`
	Subject     string   `json:"subject,omitempty"`
	Lines       []string `json:"lines,omitempty"`
}

func validHTTPURL(target string) bool { return ValidateHTTPURL(target) == nil }

// redactURLError drops the request URL from a *url.Error: webhook and Slack
// URLs carry secret tokens and must never reach logs or API responses.
func redactURLError(err error) error {
	var ue *url.Error
	if errors.As(err, &ue) {
		return ue.Err
	}
	return err
}

// ValidateHTTPURL reports whether target is an http or https URL with a host.
func ValidateHTTPURL(target string) error {
	u, err := url.Parse(target)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return fmt.Errorf("target must be an http or https URL")
	}
	return nil
}

func boundedContext(ctx context.Context, timeout time.Duration) (context.Context, context.CancelFunc) {
	if deadline, ok := ctx.Deadline(); ok && time.Until(deadline) <= timeout {
		return ctx, func() {}
	}
	return context.WithTimeout(ctx, timeout)
}

// Notify implements Notifier. Network errors and 5xx responses are retried up
// to three attempts with short backoff; the whole chain is bounded by 5s.
func (w *WebhookNotifier) Notify(ctx context.Context, n Notification) error {
	_, err := w.send(ctx, n)
	return err
}

func (w *WebhookNotifier) send(ctx context.Context, n Notification) (int, error) {
	target := n.Rule.NotifyTarget
	if !validHTTPURL(target) {
		return 0, configErrorf("webhook target must be an http or https URL")
	}
	body, err := json.Marshal(webhookPayload{Rule: n.Rule.Name, GroupKey: n.GroupKey,
		EventCount: n.EventCount, OpenedAt: n.OpenedAt.UTC().Format(time.RFC3339),
		IncidentID: n.IncidentID, IncidentURL: n.IncidentURL, Subject: sanitizeLine(n.Subject), Lines: n.Lines})
	if err != nil {
		return 0, fmt.Errorf("encode webhook payload: %w", err)
	}
	return postWithRetry(ctx, w.Client, w.Backoff, "webhook", target, body, false)
}

// postWithRetry POSTs body as JSON to target within the 5s delivery budget,
// retrying transient failures (network errors, 5xx and, when retry429 is set,
// 429) with backoff. op names the channel in error messages.
func postWithRetry(ctx context.Context, client *http.Client, backoff []time.Duration, op, target string, body []byte, retry429 bool) (int, error) {
	ctx, cancel := boundedContext(ctx, webhookTimeout)
	defer cancel()
	if client == nil {
		client = &http.Client{Timeout: webhookTimeout}
	}
	return retryDo(ctx, "post "+op, backoff, func(ctx context.Context) (bool, error) {
		return postJSON(ctx, client, op, target, body, retry429)
	})
}

func postJSON(ctx context.Context, client *http.Client, op, target string, body []byte, retry429 bool) (bool, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, target, bytes.NewReader(body))
	if err != nil {
		return false, fmt.Errorf("build %s request: %w", op, redactURLError(err))
	}
	req.Header.Set("Content-Type", "application/json")
	resp, err := client.Do(req)
	if err != nil {
		return ctx.Err() == nil, fmt.Errorf("post %s: %w", op, redactURLError(err))
	}
	defer resp.Body.Close()
	_, _ = io.Copy(io.Discard, resp.Body)
	if resp.StatusCode >= 200 && resp.StatusCode <= 299 {
		return false, nil
	}
	transient := resp.StatusCode >= 500 && resp.StatusCode <= 599 || retry429 && resp.StatusCode == http.StatusTooManyRequests
	return transient && ctx.Err() == nil, &httpStatusError{op: op, status: resp.StatusCode}
}

// SlackNotifier POSTs {"text": ...} to a Slack incoming webhook URL.
type SlackNotifier struct {
	Client  *http.Client
	Backoff []time.Duration
}

// NewSlackNotifier returns a notifier with the 5s delivery timeout.
func NewSlackNotifier() *SlackNotifier {
	return &SlackNotifier{Client: &http.Client{Timeout: webhookTimeout}}
}

func notificationSubject(n Notification) string {
	if n.Subject != "" {
		return "[SQL Audit] " + sanitizeLine(n.Subject)
	}
	s := fmt.Sprintf("[SQL Audit] %s: %s (%d events)",
		sanitizeLine(n.Rule.Name), sanitizeLine(n.GroupKey), n.EventCount)
	if n.IncidentID != "" {
		s += " #" + sanitizeLine(n.IncidentID)
	}
	return s
}

func slackSummary(n Notification) string {
	if n.Subject != "" {
		s := notificationSubject(n)
		for _, l := range n.Lines {
			s += "\n" + sanitizeLine(l)
		}
		if n.IncidentURL != "" {
			s += "\n" + sanitizeLine(n.IncidentURL)
		}
		return s
	}
	s := fmt.Sprintf("[SQL Audit] %s: %s (%d events) opened at %s",
		sanitizeLine(n.Rule.Name), sanitizeLine(n.GroupKey), n.EventCount, n.OpenedAt.UTC().Format(time.RFC3339))
	if n.IncidentID != "" {
		s += " - incident " + sanitizeLine(n.IncidentID)
	}
	if n.IncidentURL != "" {
		s += " " + sanitizeLine(n.IncidentURL)
	}
	return s
}

func sanitizeLine(s string) string {
	return strings.TrimSpace(strings.NewReplacer("\r", " ", "\n", " ").Replace(s))
}

// Notify implements Notifier. Transient failures (network errors, 5xx, 429)
// are retried like the webhook's.
func (s *SlackNotifier) Notify(ctx context.Context, n Notification) error {
	_, err := s.send(ctx, n)
	return err
}

func (s *SlackNotifier) send(ctx context.Context, n Notification) (int, error) {
	target := n.Rule.NotifyTarget
	if !validHTTPURL(target) {
		return 0, configErrorf("slack target must be an http or https URL")
	}
	body, err := json.Marshal(struct {
		Text string `json:"text"`
	}{Text: slackSummary(n)})
	if err != nil {
		return 0, fmt.Errorf("encode slack payload: %w", err)
	}
	return postWithRetry(ctx, s.Client, s.Backoff, "slack", target, body, true)
}

// SMTPConfig holds the daemon SMTP settings used by EmailNotifier.
type SMTPConfig struct {
	Host     string
	Port     int
	User     string
	Password string
	From     string
	TLS      string // starttls (default), tls or none
}

// SMTPSettings is a concurrency-safe holder for the live SMTP configuration,
// shared by the email notifier and the API so changes apply without restart.
type SMTPSettings struct {
	mu         sync.RWMutex
	cfg        SMTPConfig
	loadFailed bool
}

// NewSMTPSettings returns a holder initialised with cfg.
func NewSMTPSettings(cfg SMTPConfig) *SMTPSettings { return &SMTPSettings{cfg: cfg} }

// Get returns the current configuration.
func (h *SMTPSettings) Get() SMTPConfig {
	h.mu.RLock()
	defer h.mu.RUnlock()
	return h.cfg
}

// Set replaces the current configuration.
func (h *SMTPSettings) Set(cfg SMTPConfig) {
	h.mu.Lock()
	h.cfg = cfg
	h.mu.Unlock()
}

// MarkLoadFailed records that the stored settings could not be read, so the
// empty live configuration must not be mistaken for "nothing stored".
func (h *SMTPSettings) MarkLoadFailed() {
	h.mu.Lock()
	h.loadFailed = true
	h.mu.Unlock()
}

// LoadFailed reports whether the stored settings were unreadable at startup
// and have not been explicitly cleared since.
func (h *SMTPSettings) LoadFailed() bool {
	h.mu.RLock()
	defer h.mu.RUnlock()
	return h.loadFailed
}

// ClearLoadFailed resets the load-failed state after an explicit clear.
func (h *SMTPSettings) ClearLoadFailed() {
	h.mu.Lock()
	h.loadFailed = false
	h.mu.Unlock()
}

// Configured reports whether an SMTP host is set.
func (h *SMTPSettings) Configured() bool {
	return strings.TrimSpace(h.Get().Host) != ""
}

// EmailNotifier sends a plain-text email through SMTP. When Live is set its
// current value is used instead of SMTP.
type EmailNotifier struct {
	SMTP    SMTPConfig
	Live    *SMTPSettings
	Backoff []time.Duration
}

// NewEmailNotifier returns an email notifier for cfg.
func NewEmailNotifier(cfg SMTPConfig) *EmailNotifier {
	return &EmailNotifier{SMTP: cfg}
}

// NewLiveEmailNotifier returns an email notifier that reads settings on every send.
func NewLiveEmailNotifier(live *SMTPSettings) *EmailNotifier {
	return &EmailNotifier{Live: live}
}

func validEmailAddress(s string) bool {
	if s == "" || strings.ContainsAny(s, " \t\r\n") {
		return false
	}
	at := strings.IndexByte(s, '@')
	return at > 0 && at == strings.LastIndexByte(s, '@') && at < len(s)-1
}

func parseEmailTargets(target string) ([]string, error) {
	if strings.TrimSpace(target) == "" {
		return nil, fmt.Errorf("email notify_target must list at least one address")
	}
	parts := strings.Split(target, ",")
	out := make([]string, 0, len(parts))
	for _, raw := range parts {
		addr := strings.TrimSpace(raw)
		if !validEmailAddress(addr) {
			return nil, fmt.Errorf("invalid email address %q in email notify_target", strings.TrimSpace(raw))
		}
		out = append(out, addr)
	}
	return out, nil
}

// ValidateEmailTargets reports whether target is a comma-separated list of
// valid email addresses.
func ValidateEmailTargets(target string) error {
	_, err := parseEmailTargets(target)
	return err
}

// SMTPFailure is a delivery error with a short, safe classification that can
// be shown to API clients. Its Error text may contain server replies and must
// only be logged.
type SMTPFailure struct {
	Category string
	Err      error
}

func (e *SMTPFailure) Error() string { return e.Err.Error() }

// Unwrap returns the underlying error.
func (e *SMTPFailure) Unwrap() error { return e.Err }

func smtpFail(category string, err error) error { return &SMTPFailure{Category: category, Err: err} }

// dataSentError marks a failure after the DATA command was accepted: the
// message may have been delivered, so it must not be sent again.
type dataSentError struct{ err error }

func (e *dataSentError) Error() string { return e.err.Error() }
func (e *dataSentError) Unwrap() error { return e.err }

func buildEmailMessage(from string, recipients []string, n Notification) []byte {
	var b strings.Builder
	fmt.Fprintf(&b, "From: %s\r\n", sanitizeLine(from))
	fmt.Fprintf(&b, "To: %s\r\n", strings.Join(recipients, ", "))
	fmt.Fprintf(&b, "Subject: %s\r\n", notificationSubject(n))
	b.WriteString("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n")
	if n.Subject != "" {
		for _, l := range n.Lines {
			fmt.Fprintf(&b, "%s\r\n", sanitizeLine(l))
		}
		if n.IncidentURL != "" {
			fmt.Fprintf(&b, "Link: %s\r\n", sanitizeLine(n.IncidentURL))
		}
		return []byte(b.String())
	}
	fmt.Fprintf(&b, "Rule: %s\r\n", sanitizeLine(n.Rule.Name))
	fmt.Fprintf(&b, "Group: %s\r\n", sanitizeLine(n.GroupKey))
	fmt.Fprintf(&b, "Events: %d\r\n", n.EventCount)
	fmt.Fprintf(&b, "Opened at: %s\r\n", n.OpenedAt.UTC().Format(time.RFC3339))
	if n.IncidentID != "" {
		fmt.Fprintf(&b, "Incident: %s\r\n", sanitizeLine(n.IncidentID))
	}
	if n.IncidentURL != "" {
		fmt.Fprintf(&b, "Link: %s\r\n", sanitizeLine(n.IncidentURL))
	}
	return []byte(b.String())
}

// Notify implements Notifier using STARTTLS, implicit TLS or plain SMTP.
// Temporary SMTP failures (4xx) and network errors are retried up to three
// attempts within a 25s budget; permanent ones fail at once.
func (e *EmailNotifier) Notify(ctx context.Context, n Notification) error {
	_, err := e.send(ctx, n)
	return err
}

func (e *EmailNotifier) send(ctx context.Context, n Notification) (int, error) {
	cfg := e.SMTP
	if e.Live != nil {
		cfg = e.Live.Get()
	}
	if strings.TrimSpace(cfg.Host) == "" {
		return 0, configErrorf("smtp host is not configured")
	}
	recipients, err := parseEmailTargets(n.Rule.NotifyTarget)
	if err != nil {
		return 0, &configError{err: err}
	}
	ctx, cancel := boundedContext(ctx, emailBudget)
	defer cancel()
	return retryDo(ctx, "send email", e.Backoff, func(ctx context.Context) (bool, error) {
		err := sendMail(ctx, cfg, recipients, func(from string) []byte {
			return buildEmailMessage(from, recipients, n)
		})
		return err != nil && smtpTransient(ctx, err), err
	})
}

// SendTestEmail sends a short Spanish test message to the comma-separated
// addresses in to using cfg.
func SendTestEmail(ctx context.Context, cfg SMTPConfig, to string) error {
	recipients, err := parseEmailTargets(to)
	if err != nil {
		return err
	}
	return sendMail(ctx, cfg, recipients, func(from string) []byte {
		var b strings.Builder
		fmt.Fprintf(&b, "From: %s\r\n", sanitizeLine(from))
		fmt.Fprintf(&b, "To: %s\r\n", strings.Join(recipients, ", "))
		b.WriteString("Subject: [SQL Audit] Correo de prueba\r\n")
		b.WriteString("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n")
		b.WriteString("Este es un correo de prueba de SQL Audit. Si lo recibiste, la configuración SMTP es correcta.\r\n")
		return []byte(b.String())
	})
}

func sendMail(ctx context.Context, cfg SMTPConfig, recipients []string, build func(from string) []byte) error {
	host := strings.TrimSpace(cfg.Host)
	if host == "" {
		return configErrorf("smtp host is not configured")
	}
	var err error
	port := cfg.Port
	if port == 0 {
		port = 587
	}
	if port < 1 || port > 65535 {
		return configErrorf("smtp port %d must be between 1 and 65535", port)
	}
	from := strings.TrimSpace(cfg.From)
	if from == "" {
		from = strings.TrimSpace(cfg.User)
	}
	if from == "" {
		return configErrorf("smtp from address is not configured")
	}
	tlsMode := strings.ToLower(strings.TrimSpace(cfg.TLS))
	if tlsMode == "" {
		tlsMode = "starttls"
	}
	if tlsMode != "starttls" && tlsMode != "tls" && tlsMode != "none" {
		return configErrorf("smtp tls mode %q must be starttls, tls or none", cfg.TLS)
	}
	ctx, cancel := boundedContext(ctx, smtpTimeout)
	defer cancel()
	addr := net.JoinHostPort(host, strconv.Itoa(port))
	tlsCfg := &tls.Config{ServerName: host, MinVersion: tls.VersionTLS12}
	var conn net.Conn
	if tlsMode == "tls" {
		dialer := &tls.Dialer{NetDialer: &net.Dialer{Timeout: smtpTimeout}, Config: tlsCfg}
		conn, err = dialer.DialContext(ctx, "tcp", addr)
	} else {
		var dialer net.Dialer
		conn, err = dialer.DialContext(ctx, "tcp", addr)
	}
	if err != nil {
		category := "connection failed"
		var opErr *net.OpError
		if tlsMode == "tls" && !(errors.As(err, &opErr) && opErr.Op == "dial") {
			category = "TLS handshake failed"
		}
		return smtpFail(category, fmt.Errorf("dial smtp %s: %w", addr, err))
	}
	defer conn.Close()
	if deadline, ok := ctx.Deadline(); ok {
		if err := conn.SetDeadline(deadline); err != nil {
			return fmt.Errorf("set smtp deadline: %w", err)
		}
	}
	c, err := smtp.NewClient(conn, host)
	if err != nil {
		return smtpFail("connection failed", fmt.Errorf("connect smtp %s: %w", host, err))
	}
	defer c.Close()
	if tlsMode == "starttls" {
		if ok, _ := c.Extension("STARTTLS"); !ok {
			return smtpFail("TLS handshake failed", fmt.Errorf("smtp server %s does not support STARTTLS", host))
		}
		if err := c.StartTLS(tlsCfg); err != nil {
			return smtpFail("TLS handshake failed", fmt.Errorf("start smtp tls: %w", err))
		}
	}
	if cfg.User != "" {
		auth := smtp.PlainAuth("", cfg.User, cfg.Password, host)
		if err := c.Auth(auth); err != nil {
			return smtpFail("authentication failed", fmt.Errorf("smtp auth: %w", err))
		}
	}
	if err := c.Mail(from); err != nil {
		return smtpFail("sender or recipient rejected", fmt.Errorf("smtp mail from: %w", err))
	}
	for _, rcpt := range recipients {
		if err := c.Rcpt(rcpt); err != nil {
			return smtpFail("sender or recipient rejected", fmt.Errorf("smtp rcpt to: %w", err))
		}
	}
	w, err := c.Data()
	if err != nil {
		return fmt.Errorf("smtp data: %w", err)
	}
	// From here the server may already have accepted the message, so no error
	// is retried (dataSentError): a retry could deliver it twice.
	if _, err := w.Write(build(from)); err != nil {
		_ = w.Close()
		return &dataSentError{fmt.Errorf("write smtp data: %w", err)}
	}
	if err := w.Close(); err != nil {
		return &dataSentError{fmt.Errorf("finish smtp data: %w", err)}
	}
	// The server accepted the message at w.Close(); a failing QUIT must not
	// report a failure, or a retry would send the message twice.
	_ = c.Quit()
	return nil
}

// DefaultNotifiers maps the supported channels to their notifiers. Optional
// SMTP settings configure the email notifier.
func DefaultNotifiers(smtpConfig ...SMTPConfig) map[string]Notifier {
	var cfg SMTPConfig
	if len(smtpConfig) > 0 {
		cfg = smtpConfig[0]
	}
	return map[string]Notifier{
		"log":     LogNotifier{},
		"webhook": NewWebhookNotifier(),
		"email":   NewEmailNotifier(cfg),
		"slack":   NewSlackNotifier(),
	}
}
