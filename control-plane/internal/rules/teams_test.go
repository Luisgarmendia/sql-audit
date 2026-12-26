package rules

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

type teamsCard struct {
	Type        string `json:"type"`
	Attachments []struct {
		ContentType string `json:"contentType"`
		Content     struct {
			Schema  string `json:"$schema"`
			Type    string `json:"type"`
			Version string `json:"version"`
			Body    []struct {
				Type  string `json:"type"`
				Text  string `json:"text"`
				Facts []struct {
					Title string `json:"title"`
					Value string `json:"value"`
				} `json:"facts"`
			} `json:"body"`
			Actions []struct {
				Type  string `json:"type"`
				Title string `json:"title"`
				URL   string `json:"url"`
			} `json:"actions"`
		} `json:"content"`
	} `json:"attachments"`
}

func postTeams(t *testing.T, n Notification) (teamsCard, string) {
	t.Helper()
	var raw []byte
	var ctype string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		raw, _ = io.ReadAll(r.Body)
		ctype = r.Header.Get("Content-Type")
		w.WriteHeader(http.StatusAccepted)
	}))
	defer srv.Close()
	n.Rule.NotifyTarget = srv.URL + "/webhook"
	nt := NewTeamsNotifier()
	nt.Client = loopbackHTTPClient()
	if err := nt.Notify(context.Background(), n); err != nil {
		t.Fatalf("notify: %v", err)
	}
	if ctype != "application/json" {
		t.Fatalf("content type = %q", ctype)
	}
	var card teamsCard
	if err := json.Unmarshal(raw, &card); err != nil {
		t.Fatalf("payload %s: %v", raw, err)
	}
	return card, string(raw)
}

func TestTeamsIncidentCard(t *testing.T) {
	card, _ := postTeams(t, Notification{
		Rule: store.AlarmRule{Name: "failed logins"}, GroupKey: `{"principal":"sa"}`, EventCount: 7,
		OpenedAt: time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC), IncidentID: "inc1", IncidentURL: "https://c.example.com/?incident=inc1",
	})
	if card.Type != "message" || len(card.Attachments) != 1 {
		t.Fatalf("envelope = %+v", card)
	}
	a := card.Attachments[0]
	if a.ContentType != "application/vnd.microsoft.card.adaptive" || a.Content.Type != "AdaptiveCard" ||
		a.Content.Schema != "http://adaptivecards.io/schemas/adaptive-card.json" || a.Content.Version != "1.4" {
		t.Fatalf("card header = %+v", a)
	}
	if len(a.Content.Body) != 2 || a.Content.Body[0].Type != "TextBlock" || !strings.Contains(a.Content.Body[0].Text, "failed logins") ||
		a.Content.Body[1].Type != "FactSet" {
		t.Fatalf("body = %+v", a.Content.Body)
	}
	facts := map[string]string{}
	for _, f := range a.Content.Body[1].Facts {
		facts[f.Title] = f.Value
	}
	for k, want := range map[string]string{"Rule": "failed logins", "Status": "open", "Group": `{"principal":"sa"}`, "Events": "7", "Time": "2026-03-01T10:00:00Z"} {
		if facts[k] != want {
			t.Errorf("fact %s = %q, want %q (all %v)", k, facts[k], want, facts)
		}
	}
	if len(a.Content.Actions) != 1 || a.Content.Actions[0].Type != "Action.OpenUrl" || a.Content.Actions[0].URL != "https://c.example.com/?incident=inc1" {
		t.Fatalf("actions = %+v", a.Content.Actions)
	}
}

func TestTeamsCustomCardAndNoLink(t *testing.T) {
	card, raw := postTeams(t, Notification{
		Rule:    store.AlarmRule{Name: "audit_health"},
		Subject: "inst-1 critical", Lines: []string{"Instance: inst-1", "- audit disabled"},
		OpenedAt: time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC),
	})
	a := card.Attachments[0].Content
	if !strings.Contains(a.Body[0].Text, "inst-1 critical") {
		t.Fatalf("title = %q", a.Body[0].Text)
	}
	if len(a.Actions) != 0 || strings.Contains(raw, `"actions"`) {
		t.Fatalf("no public URL must mean no action: %s", raw)
	}
	var facts, text []string
	for _, b := range a.Body[1:] {
		for _, f := range b.Facts {
			facts = append(facts, f.Title+"="+f.Value)
		}
		if b.Type == "TextBlock" {
			text = append(text, b.Text)
		}
	}
	if !strings.Contains(strings.Join(facts, "|"), "Instance=inst-1") || !strings.Contains(strings.Join(facts, "|"), "Time=2026-03-01T10:00:00Z") {
		t.Errorf("facts = %v", facts)
	}
	if strings.Join(text, "|") != "- audit disabled" {
		t.Errorf("text lines = %v", text)
	}
}

func TestTeamsRejectsBadTargetAndHidesURL(t *testing.T) {
	err := NewTeamsNotifier().Notify(context.Background(), Notification{Rule: store.AlarmRule{NotifyTarget: "ftp://x"}})
	if err == nil || !strings.Contains(err.Error(), "teams target must be an http or https URL") {
		t.Fatalf("err = %v", err)
	}
}
