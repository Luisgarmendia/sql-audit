package rules

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/netguard"
)

const (
	teamsMaxLines     = 20
	teamsMaxLineRunes = 500
)

// TeamsNotifier POSTs an Adaptive Card to a Microsoft Teams incoming webhook
// (the Workflows "Post to a channel when a webhook request is received" URL,
// or a legacy Incoming Webhook connector URL).
//
// The body is the message envelope both accept today:
//
//	{"type":"message","attachments":[{"contentType":"application/vnd.microsoft.card.adaptive",
//	  "content":{"$schema":"http://adaptivecards.io/schemas/adaptive-card.json",
//	    "type":"AdaptiveCard","version":"1.4","body":[TextBlock title, FactSet, ...],
//	    "actions":[Action.OpenUrl]}}]}
//
// Legacy Office 365 MessageCards are not used: Microsoft is retiring that
// connector format. Teams answers 200 or 202 on success.
type TeamsNotifier struct {
	Client  *http.Client
	Backoff []time.Duration
}

// NewTeamsNotifier returns a notifier with the 5s delivery timeout.
func NewTeamsNotifier() *TeamsNotifier {
	return &TeamsNotifier{Client: netguard.NewClient(webhookTimeout)}
}

type teamsFact struct {
	Title string `json:"title"`
	Value string `json:"value"`
}

type teamsElement struct {
	Type   string      `json:"type"`
	Text   string      `json:"text,omitempty"`
	Wrap   bool        `json:"wrap,omitempty"`
	Weight string      `json:"weight,omitempty"`
	Size   string      `json:"size,omitempty"`
	Facts  []teamsFact `json:"facts,omitempty"`
}

type teamsAction struct {
	Type  string `json:"type"`
	Title string `json:"title"`
	URL   string `json:"url"`
}

type teamsCardContent struct {
	Schema  string         `json:"$schema"`
	Type    string         `json:"type"`
	Version string         `json:"version"`
	Body    []teamsElement `json:"body"`
	Actions []teamsAction  `json:"actions,omitempty"`
}

type teamsAttachment struct {
	ContentType string           `json:"contentType"`
	Content     teamsCardContent `json:"content"`
}

type teamsMessage struct {
	Type        string            `json:"type"`
	Attachments []teamsAttachment `json:"attachments"`
}

func clipRunes(s string, max int) string {
	if r := []rune(s); len(r) > max {
		return string(r[:max]) + "…"
	}
	return s
}

// buildTeamsMessage renders n as a compact card: a title, a fact set (rule or
// agent, status, group or reasons, time) and a link when IncidentURL is set.
// Incident notifications show rule, status, group, events and time; custom
// notifications (Subject set) turn "Key: value" lines into facts and keep the
// other lines as text.
func buildTeamsMessage(n Notification) teamsMessage {
	title := teamsElement{Type: "TextBlock", Text: notificationSubject(n), Weight: "Bolder", Size: "Medium", Wrap: true}
	var facts []teamsFact
	var extra []teamsElement
	if n.Subject != "" {
		for i, l := range n.Lines {
			if i >= teamsMaxLines {
				break
			}
			l = clipRunes(sanitizeLine(l), teamsMaxLineRunes)
			if k, v, ok := strings.Cut(l, ": "); ok && k != "" && !strings.HasPrefix(l, "-") {
				facts = append(facts, teamsFact{Title: k, Value: v})
			} else if l != "" {
				extra = append(extra, teamsElement{Type: "TextBlock", Text: l, Wrap: true})
			}
		}
	} else {
		facts = append(facts,
			teamsFact{Title: "Rule", Value: clipRunes(sanitizeLine(n.Rule.Name), teamsMaxLineRunes)},
			teamsFact{Title: "Status", Value: "open"},
			teamsFact{Title: "Group", Value: clipRunes(sanitizeLine(n.GroupKey), teamsMaxLineRunes)},
			teamsFact{Title: "Events", Value: fmt.Sprint(n.EventCount)})
	}
	if !n.OpenedAt.IsZero() {
		facts = append(facts, teamsFact{Title: "Time", Value: n.localTime(n.OpenedAt)})
	}
	body := []teamsElement{title}
	if len(facts) > 0 {
		body = append(body, teamsElement{Type: "FactSet", Facts: facts})
	}
	body = append(body, extra...)
	card := teamsCardContent{
		Schema: "http://adaptivecards.io/schemas/adaptive-card.json", Type: "AdaptiveCard", Version: "1.4", Body: body,
	}
	if n.IncidentURL != "" {
		card.Actions = []teamsAction{{Type: "Action.OpenUrl", Title: "Open in SQL Audit", URL: sanitizeLine(n.IncidentURL)}}
	}
	return teamsMessage{Type: "message", Attachments: []teamsAttachment{{ContentType: "application/vnd.microsoft.card.adaptive", Content: card}}}
}

// Notify implements Notifier.
func (t *TeamsNotifier) Notify(ctx context.Context, n Notification) error {
	_, err := t.send(ctx, n)
	return err
}

func (t *TeamsNotifier) send(ctx context.Context, n Notification) (int, error) {
	target := n.Rule.NotifyTarget
	if !validHTTPURL(target) {
		return 0, configErrorf("teams target must be an http or https URL")
	}
	body, err := json.Marshal(buildTeamsMessage(n))
	if err != nil {
		return 0, fmt.Errorf("encode teams payload: %w", err)
	}
	return postWithRetry(ctx, t.Client, t.Backoff, "teams", target, body, true)
}
