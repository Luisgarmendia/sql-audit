package rules

import (
	"bytes"
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"html"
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

	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/netguard"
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
	// Location is the zone of the times in the message texts. The Router sets
	// the platform zone when it is nil.
	Location *time.Location
	// Lang is the language of the message texts; empty is Spanish. The Router
	// resolves SQLAUDIT_LANG when it is empty.
	Lang i18n.Lang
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
	msg := "alarm incident opened"
	if n.Subject != "" {
		msg = n.Subject
	}
	if len(n.Lines) > 0 {
		attrs = append(attrs, "detail", strings.Join(n.Lines, " "))
	}
	lg.WarnContext(ctx, msg, attrs...)
	return nil
}

// WebhookNotifier POSTs a JSON payload to the rule's notify_target URL.
type WebhookNotifier struct {
	Client  *http.Client
	Backoff []time.Duration
}

// NewWebhookNotifier returns a notifier with the 5s delivery timeout.
func NewWebhookNotifier() *WebhookNotifier {
	return &WebhookNotifier{Client: netguard.NewClient(webhookTimeout)}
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

// validHTTPURL checks only the http/https URL shape. Delivery callers rely
// on the guarded HTTP client (or an explicitly injected test client) for
// address vetting, so save-time literal checks do not block test fixtures.
func validHTTPURL(target string) bool {
	u, err := url.Parse(target)
	return err == nil && (u.Scheme == "http" || u.Scheme == "https") && u.Host != ""
}

// redactURLError drops the request URL from a *url.Error: webhook and Slack
// URLs carry secret tokens and must never reach logs or API responses.
func redactURLError(err error) error {
	var ue *url.Error
	if errors.As(err, &ue) {
		return ue.Err
	}
	return err
}

// ValidateHTTPURL reports whether target is an http or https URL with a host
// that is not an internal literal address or localhost name. Hostnames that
// resolve internally are refused when the delivery client dials.
func ValidateHTTPURL(target string) error {
	return netguard.ValidateURL(target)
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
		client = netguard.NewClient(webhookTimeout)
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
		cause := redactURLError(err)
		if errors.Is(cause, netguard.ErrForbiddenAddress) {
			return false, configErrorf("%s target address is not allowed", op)
		}
		return ctx.Err() == nil, fmt.Errorf("post %s: %w", op, cause)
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
	return &SlackNotifier{Client: netguard.NewClient(webhookTimeout)}
}

// emailSeverity is the visual and verbal severity of an email notification.
type emailSeverity struct {
	ES    string
	EN    string
	Color string
	Soft  string
}

func (s emailSeverity) label(lang i18n.Lang) string { return i18n.Pick(lang, s.ES, s.EN) }

func notificationLang(n Notification) i18n.Lang {
	if n.Lang != "" {
		return n.Lang
	}
	return i18n.ES
}

var (
	severityCritical  = emailSeverity{ES: "CRÍTICO", EN: "CRITICAL", Color: "#b42318", Soft: "#fee4e2"}
	severityWarning   = emailSeverity{ES: "ADVERTENCIA", EN: "WARNING", Color: "#b54708", Soft: "#fef0c7"}
	severityRecovered = emailSeverity{ES: "RECUPERADO", EN: "RECOVERED", Color: "#067647", Soft: "#dcfae6"}
	severityInfo      = emailSeverity{ES: "INFO", EN: "INFO", Color: "#175cd3", Soft: "#dbe8fe"}
)

// notificationState returns the state line of a custom message (audit health),
// or the localized word for an incident notification.
func notificationState(n Notification) string {
	for _, line := range n.Lines {
		for _, prefix := range []string{"Estado:", "Status:"} {
			if len(line) >= len(prefix) && strings.EqualFold(line[:len(prefix)], prefix) {
				return strings.TrimSpace(line[len(prefix):])
			}
		}
	}
	if n.Subject == "" {
		return i18n.Pick(notificationLang(n), "Abierto", "Open")
	}
	return ""
}

// notificationSeverity classifies a notification from its subject and state.
// Incident notifications are always critical; custom (health) messages follow
// the status the monitor wrote, with the current state winning over the
// previous one mentioned in parentheses.
func notificationSeverity(n Notification) emailSeverity {
	if n.Subject == "" {
		return severityCritical
	}
	subject := strings.ToLower(n.Subject)
	state := strings.ToLower(notificationState(n))
	switch {
	case strings.Contains(subject, "recuperad") || strings.Contains(subject, "recovered") || strings.HasPrefix(state, "ok") || strings.Contains(state, "recuperad") || strings.Contains(state, "recovered"):
		return severityRecovered
	case strings.Contains(subject, "critical") || strings.Contains(subject, "crítico") || strings.Contains(subject, "critico") || strings.HasPrefix(state, "critical"):
		return severityCritical
	case strings.Contains(subject, "warning") || strings.Contains(subject, "advert") || strings.HasPrefix(state, "warning"):
		return severityWarning
	default:
		return severityInfo
	}
}

func groupKeyValues(groupKey string) map[string]string {
	var raw map[string]any
	if err := json.Unmarshal([]byte(groupKey), &raw); err != nil {
		return nil
	}
	out := make(map[string]string, len(raw))
	for k, v := range raw {
		out[k] = fmt.Sprint(v)
	}
	return out
}

// notificationInstance returns the audited instance a notification is about:
// the group key for audit health messages, the instance_id group field for an
// incident, or an "Instancia:"/"Instance:" line as a fallback.
func notificationInstance(n Notification) string {
	if n.Subject != "" {
		if n.GroupKey != "" {
			return n.GroupKey
		}
		for _, line := range n.Lines {
			for _, prefix := range []string{"Instancia:", "Instance:"} {
				if len(line) >= len(prefix) && strings.EqualFold(line[:len(prefix)], prefix) {
					return strings.TrimSpace(line[len(prefix):])
				}
			}
		}
		return ""
	}
	return groupKeyValues(n.GroupKey)["instance_id"]
}

func incidentEmailSubject(n Notification) string {
	parts := []string{severityCritical.label(notificationLang(n))}
	if name := sanitizeLine(n.Rule.Name); name != "" {
		parts = append(parts, name)
	}
	if group := sanitizeLine(n.GroupKey); group != "" {
		parts = append(parts, group)
	}
	s := "[SQL Audit] " + strings.Join(parts, " · ")
	if n.IncidentID != "" {
		s += " #" + sanitizeLine(n.IncidentID)
	}
	return s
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

// emailSubject is the email-specific subject: it names the severity and the
// affected instance, and keeps the incident id suffix when there is one.
func emailSubject(n Notification) string {
	if n.Subject != "" {
		instance := sanitizeLine(notificationInstance(n))
		if instance == "" {
			return "[SQL Audit] " + sanitizeLine(n.Subject)
		}
		return fmt.Sprintf("[SQL Audit] %s · %s", notificationSeverity(n).label(notificationLang(n)), instance)
	}
	return incidentEmailSubject(n)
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
		sanitizeLine(n.Rule.Name), sanitizeLine(n.GroupKey), n.EventCount, n.localTime(n.OpenedAt))
	if n.IncidentID != "" {
		s += " - incident " + sanitizeLine(n.IncidentID)
	}
	for _, l := range n.Lines {
		s += "\n" + sanitizeLine(l)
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

// renderEmailText is the plain-text fallback of the notification email.
func renderEmailText(n Notification) string {
	var b strings.Builder
	if n.Subject != "" {
		for _, l := range n.Lines {
			fmt.Fprintf(&b, "%s\r\n", sanitizeLine(l))
		}
		if n.IncidentURL != "" {
			fmt.Fprintf(&b, "Link: %s\r\n", sanitizeLine(n.IncidentURL))
		}
		return b.String()
	}
	fmt.Fprintf(&b, "Rule: %s\r\n", sanitizeLine(n.Rule.Name))
	fmt.Fprintf(&b, "Group: %s\r\n", sanitizeLine(n.GroupKey))
	fmt.Fprintf(&b, "Events: %d\r\n", n.EventCount)
	fmt.Fprintf(&b, "Opened at: %s\r\n", n.localTime(n.OpenedAt))
	if n.IncidentID != "" {
		fmt.Fprintf(&b, "Incident: %s\r\n", sanitizeLine(n.IncidentID))
	}
	for _, l := range n.Lines {
		fmt.Fprintf(&b, "%s\r\n", sanitizeLine(l))
	}
	if n.IncidentURL != "" {
		fmt.Fprintf(&b, "Link: %s\r\n", sanitizeLine(n.IncidentURL))
	}
	return b.String()
}

type emailFact struct{ Label, Value string }

func thresholdWindow(lang i18n.Lang, r store.AlarmRule) string {
	var parts []string
	if r.Threshold > 0 {
		parts = append(parts, i18n.Pick(lang,
			fmt.Sprintf("≥ %d eventos", r.Threshold),
			fmt.Sprintf("≥ %d events", r.Threshold)))
	}
	if r.WindowSeconds > 0 {
		parts = append(parts, i18n.Pick(lang,
			fmt.Sprintf("ventana %ds", r.WindowSeconds),
			fmt.Sprintf("window %ds", r.WindowSeconds)))
	}
	return strings.Join(parts, " / ")
}

func emailFacts(n Notification) []emailFact {
	lang := notificationLang(n)
	var facts []emailFact
	instance := notificationInstance(n)
	if instance != "" {
		facts = append(facts, emailFact{i18n.Pick(lang, "Instancia", "Instance"), instance})
	}
	if n.Subject == "" {
		if n.GroupKey != "" && n.GroupKey != instance {
			facts = append(facts, emailFact{i18n.Pick(lang, "Grupo / principal", "Group / principal"), n.GroupKey})
		}
		facts = append(facts, emailFact{i18n.Pick(lang, "Eventos", "Events"), strconv.Itoa(n.EventCount)})
		if !n.OpenedAt.IsZero() {
			facts = append(facts, emailFact{i18n.Pick(lang, "Abierto", "Opened"), n.localTime(n.OpenedAt)})
		}
		if n.IncidentID != "" {
			facts = append(facts, emailFact{i18n.Pick(lang, "Incidente", "Incident"), n.IncidentID})
		}
		facts = append(facts, emailFact{i18n.Pick(lang, "Estado", "Status"), i18n.Pick(lang, "Abierto", "Open")})
	} else {
		if state := notificationState(n); state != "" {
			facts = append(facts, emailFact{i18n.Pick(lang, "Estado", "Status"), state})
		}
		if !n.OpenedAt.IsZero() {
			facts = append(facts, emailFact{i18n.Pick(lang, "Reportado", "Reported"), n.localTime(n.OpenedAt)})
		}
	}
	if tw := thresholdWindow(lang, n.Rule); tw != "" {
		facts = append(facts, emailFact{i18n.Pick(lang, "Umbral / ventana", "Threshold / window"), tw})
	}
	return facts
}

func emailReasons(n Notification) []string {
	var out []string
	for _, l := range n.Lines {
		l = strings.TrimSpace(l)
		if strings.HasPrefix(l, "- ") {
			out = append(out, strings.TrimSpace(l[2:]))
		}
	}
	return out
}

// emailDetails returns custom-message lines that are neither the instance,
// the state nor a reason, so nothing of the message is lost in the HTML part.
func emailDetails(n Notification) []string {
	var out []string
	for _, l := range n.Lines {
		trimmed := strings.TrimSpace(l)
		lower := strings.ToLower(trimmed)
		if trimmed == "" || strings.HasPrefix(trimmed, "- ") ||
			strings.HasPrefix(lower, "instancia:") || strings.HasPrefix(lower, "instance:") ||
			strings.HasPrefix(lower, "estado:") || strings.HasPrefix(lower, "status:") {
			continue
		}
		out = append(out, trimmed)
	}
	return out
}

func emailTitle(n Notification) string {
	if n.Subject != "" {
		if instance := notificationInstance(n); instance != "" {
			return i18n.Pick(notificationLang(n), "Salud de la auditoría · ", "Audit health · ") + instance
		}
		return sanitizeLine(n.Subject)
	}
	return sanitizeLine(n.Rule.Name)
}

// renderEmailHTML renders the HTML part of a notification email with inline
// styles only, so it survives mail clients that strip stylesheets and loads
// nothing from the network.
func renderEmailHTML(n Notification) string {
	lang := notificationLang(n)
	sev := notificationSeverity(n)
	title := emailTitle(n)
	var b strings.Builder
	b.WriteString("<!DOCTYPE html>\n<html lang=\"" + i18n.Pick(lang, "es", "en") + "\">\n<head>\n<meta charset=\"utf-8\">\n")
	b.WriteString("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n")
	fmt.Fprintf(&b, "<title>%s</title>\n</head>\n", html.EscapeString(title))
	b.WriteString(`<body style="margin:0;padding:24px 12px;background:#f4f5f7;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#1d2939;">` + "\n")
	b.WriteString(`<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="border-collapse:collapse;"><tr><td align="center">` + "\n")
	b.WriteString(`<table role="presentation" width="600" cellpadding="0" cellspacing="0" style="width:100%;max-width:600px;background:#ffffff;border:1px solid #e4e7ec;border-radius:10px;overflow:hidden;">` + "\n")
	fmt.Fprintf(&b, `<tr><td style="height:5px;background:%s;font-size:0;line-height:0;">&nbsp;</td></tr>`+"\n", sev.Color)
	b.WriteString(`<tr><td style="padding:24px 28px 4px 28px;">` + "\n")
	fmt.Fprintf(&b, `<span style="display:inline-block;padding:4px 10px;border-radius:999px;background:%s;color:%s;font-size:12px;font-weight:700;letter-spacing:.04em;text-transform:uppercase;">%s</span>`+"\n", sev.Soft, sev.Color, html.EscapeString(sev.label(lang)))
	fmt.Fprintf(&b, `<h1 style="margin:14px 0 0 0;font-size:20px;line-height:1.3;font-weight:700;color:#101828;">%s</h1>`+"\n", html.EscapeString(title))
	b.WriteString("</td></tr>\n")
	if facts := emailFacts(n); len(facts) > 0 {
		b.WriteString(`<tr><td style="padding:16px 28px 0 28px;">` + "\n")
		b.WriteString(`<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="border-collapse:collapse;font-size:14px;">` + "\n")
		for _, f := range facts {
			b.WriteString("<tr>")
			fmt.Fprintf(&b, `<td style="padding:8px 12px 8px 0;color:#667085;width:38%%;vertical-align:top;border-bottom:1px solid #f2f4f7;">%s</td>`, html.EscapeString(f.Label))
			fmt.Fprintf(&b, `<td style="padding:8px 0;color:#1d2939;font-weight:600;vertical-align:top;border-bottom:1px solid #f2f4f7;word-break:break-word;">%s</td>`, html.EscapeString(f.Value))
			b.WriteString("</tr>\n")
		}
		b.WriteString("</table>\n</td></tr>\n")
	}
	if reasons := emailReasons(n); len(reasons) > 0 {
		b.WriteString(`<tr><td style="padding:18px 28px 0 28px;">` + "\n")
		b.WriteString(`<h2 style="margin:0;font-size:13px;font-weight:700;letter-spacing:.04em;text-transform:uppercase;color:#667085;">` + i18n.Pick(lang, "Motivos", "Reasons") + `</h2>` + "\n")
		b.WriteString(`<ul style="margin:8px 0 0 0;padding-left:20px;color:#1d2939;font-size:14px;line-height:1.6;">` + "\n")
		for _, r := range reasons {
			fmt.Fprintf(&b, `<li style="margin:0 0 6px 0;">%s</li>`+"\n", html.EscapeString(r))
		}
		b.WriteString("</ul>\n</td></tr>\n")
	}
	if details := emailDetails(n); len(details) > 0 {
		b.WriteString(`<tr><td style="padding:18px 28px 0 28px;color:#1d2939;font-size:14px;line-height:1.6;">` + "\n")
		for _, d := range details {
			fmt.Fprintf(&b, `<p style="margin:0 0 6px 0;">%s</p>`+"\n", html.EscapeString(d))
		}
		b.WriteString("</td></tr>\n")
	}
	if link := strings.TrimSpace(n.IncidentURL); link != "" {
		if ValidateHTTPURL(link) == nil {
			b.WriteString(`<tr><td style="padding:22px 28px 4px 28px;">` + "\n")
			fmt.Fprintf(&b, `<a href="%s" style="display:inline-block;padding:10px 18px;border-radius:8px;background:#175cd3;color:#ffffff;font-size:14px;font-weight:600;text-decoration:none;">%s</a>`+"\n", html.EscapeString(link), i18n.Pick(lang, "Abrir en la consola", "Open in console"))
			b.WriteString("</td></tr>\n")
		} else {
			fmt.Fprintf(&b, `<tr><td style="padding:18px 28px 0 28px;color:#475467;font-size:13px;line-height:1.5;word-break:break-all;">%s</td></tr>`+"\n", html.EscapeString(link))
		}
	}
	b.WriteString(`<tr><td style="padding:20px 28px 24px 28px;border-top:1px solid #eaecf0;color:#667085;font-size:12px;line-height:1.5;">` + i18n.Pick(lang, "SQL Audit · notificación automática", "SQL Audit · automatic notification") + `</td></tr>` + "\n")
	b.WriteString("</table>\n</td></tr></table>\n</body>\n</html>\n")
	return b.String()
}

// crlf normalises line endings to the CRLF MIME requires.
func crlf(s string) string {
	s = strings.ReplaceAll(s, "\r\n", "\n")
	return strings.ReplaceAll(s, "\n", "\r\n")
}

func emailBoundary(content string) string {
	for i := 0; ; i++ {
		candidate := fmt.Sprintf("sql-audit-alt-%d", i)
		if !strings.Contains(content, candidate) {
			return candidate
		}
	}
}

func buildEmailMessage(from string, recipients []string, n Notification) []byte {
	text := crlf(renderEmailText(n))
	if !strings.HasSuffix(text, "\r\n") {
		text += "\r\n"
	}
	htmlPart := crlf(renderEmailHTML(n))
	if !strings.HasSuffix(htmlPart, "\r\n") {
		htmlPart += "\r\n"
	}
	boundary := emailBoundary(text + htmlPart)
	cleanRecipients := make([]string, len(recipients))
	for i, r := range recipients {
		cleanRecipients[i] = sanitizeLine(r)
	}
	var b strings.Builder
	fmt.Fprintf(&b, "From: %s\r\n", sanitizeLine(from))
	fmt.Fprintf(&b, "To: %s\r\n", strings.Join(cleanRecipients, ", "))
	fmt.Fprintf(&b, "Subject: %s\r\n", emailSubject(n))
	b.WriteString("MIME-Version: 1.0\r\n")
	fmt.Fprintf(&b, "Content-Type: multipart/alternative; boundary=\"%s\"\r\n\r\n", boundary)
	fmt.Fprintf(&b, "--%s\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n", boundary)
	b.WriteString(text)
	fmt.Fprintf(&b, "--%s\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n", boundary)
	b.WriteString(htmlPart)
	fmt.Fprintf(&b, "--%s--\r\n", boundary)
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

// SendTestEmail sends a short test message in the language from SQLAUDIT_LANG
// to the comma-separated addresses in to using cfg.
func SendTestEmail(ctx context.Context, cfg SMTPConfig, to string) error {
	return SendTestEmailLang(ctx, cfg, to, i18n.FromEnv())
}

// SendTestEmailLang sends a short test message in lang to the comma-separated
// addresses in to using cfg.
func SendTestEmailLang(ctx context.Context, cfg SMTPConfig, to string, lang i18n.Lang) error {
	recipients, err := parseEmailTargets(to)
	if err != nil {
		return err
	}
	return sendMail(ctx, cfg, recipients, func(from string) []byte {
		var b strings.Builder
		fmt.Fprintf(&b, "From: %s\r\n", sanitizeLine(from))
		fmt.Fprintf(&b, "To: %s\r\n", strings.Join(recipients, ", "))
		b.WriteString("Subject: [SQL Audit] " + i18n.Pick(lang, "Correo de prueba", "Test email") + "\r\n")
		b.WriteString("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n")
		b.WriteString(i18n.Pick(lang,
			"Este es un correo de prueba de SQL Audit. Si lo recibiste, la configuración SMTP es correcta.",
			"This is a test email from SQL Audit. If you received it, the SMTP configuration is correct.") + "\r\n")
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
	if err := netguard.ValidateStaticHostForService(host); err != nil {
		return smtpFail("connection failed", fmt.Errorf("dial smtp %s: %w", addr, err))
	}
	tlsCfg := &tls.Config{ServerName: host, MinVersion: tls.VersionTLS12}
	var conn net.Conn
	if tlsMode == "tls" {
		dialer := &tls.Dialer{NetDialer: netguard.NewDialerForService(smtpTimeout), Config: tlsCfg}
		conn, err = dialer.DialContext(ctx, "tcp", addr)
	} else {
		dialer := netguard.NewDialerForService(smtpTimeout)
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
