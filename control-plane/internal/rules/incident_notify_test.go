package rules

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	testIncidentID  = "inc-123"
	testIncidentURL = "https://audit.example.com/?view=alarms&incident=inc-123"
)

func incidentNotification(url string) Notification {
	return Notification{
		Rule:        store.AlarmRule{Name: "failed logins", NotifyChannel: "log", NotifyTarget: "ops@example.com"},
		GroupKey:    `{"principal":"alice"}`,
		EventCount:  5,
		OpenedAt:    now,
		IncidentID:  testIncidentID,
		IncidentURL: url,
	}
}

func TestWebhookPayloadIncludesIncident(t *testing.T) {
	for _, tc := range []struct{ name, url, wantURL string }{
		{"with link", testIncidentURL, testIncidentURL},
		{"without link", "", ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var mu sync.Mutex
			var body map[string]any
			srv := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
				mu.Lock()
				defer mu.Unlock()
				_ = json.NewDecoder(r.Body).Decode(&body)
			}))
			defer srv.Close()
			n := incidentNotification(tc.url)
			n.Rule.NotifyTarget = srv.URL
			w := NewWebhookNotifier()
			w.Client = loopbackHTTPClient()
			if err := w.Notify(context.Background(), n); err != nil {
				t.Fatal(err)
			}
			mu.Lock()
			defer mu.Unlock()
			if body["incident_id"] != testIncidentID {
				t.Fatalf("incident_id = %v in %v", body["incident_id"], body)
			}
			got, has := body["incident_url"]
			if tc.wantURL == "" && has {
				t.Fatalf("incident_url present without a public URL: %v", got)
			}
			if tc.wantURL != "" && got != tc.wantURL {
				t.Fatalf("incident_url = %v, want %s", got, tc.wantURL)
			}
			if body["rule"] != "failed logins" || body["event_count"] != float64(5) ||
				body["opened_at"] != now.Format(time.RFC3339) || body["group_key"] != `{"principal":"alice"}` {
				t.Fatalf("existing fields changed: %v", body)
			}
		})
	}
}

func TestSlackTextIncludesIncident(t *testing.T) {
	for _, tc := range []struct{ name, url string }{{"with link", testIncidentURL}, {"without link", ""}} {
		t.Run(tc.name, func(t *testing.T) {
			var mu sync.Mutex
			var body map[string]any
			srv := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
				mu.Lock()
				defer mu.Unlock()
				_ = json.NewDecoder(r.Body).Decode(&body)
			}))
			defer srv.Close()
			n := incidentNotification(tc.url)
			n.Rule.NotifyTarget = srv.URL
			w := NewSlackNotifier()
			w.Client = loopbackHTTPClient()
			if err := w.Notify(context.Background(), n); err != nil {
				t.Fatal(err)
			}
			mu.Lock()
			defer mu.Unlock()
			text, _ := body["text"].(string)
			if !strings.Contains(text, testIncidentID) || !strings.Contains(text, "failed logins") ||
				strings.ContainsAny(text, "\r\n") {
				t.Fatalf("slack text = %q", text)
			}
			if has := strings.Contains(text, "?view=alarms"); has != (tc.url != "") {
				t.Fatalf("link presence = %v for url %q: %q", has, tc.url, text)
			}
		})
	}
}

func TestEmailIncludesIncident(t *testing.T) {
	for _, tc := range []struct{ name, url string }{{"with link", testIncidentURL}, {"without link", ""}} {
		t.Run(tc.name, func(t *testing.T) {
			host, port, cap, done := startFakeSMTP(t)
			en := &EmailNotifier{SMTP: SMTPConfig{Host: host, Port: port, From: "alerts@example.com", TLS: "none"}}
			if err := en.Notify(context.Background(), incidentNotification(tc.url)); err != nil {
				t.Fatal(err)
			}
			select {
			case <-done:
			case <-time.After(2 * time.Second):
				t.Fatal("fake SMTP did not finish")
			}
			_, _, data := cap.snapshot()
			if !strings.Contains(data, "Subject: [SQL Audit] CRÍTICO · failed logins · "+`{"principal":"alice"}`+" #"+testIncidentID) {
				t.Errorf("subject lacks incident id:\n%s", data)
			}
			if !strings.Contains(data, "Incident: "+testIncidentID) {
				t.Errorf("body lacks incident id:\n%s", data)
			}
			if has := strings.Contains(data, "Link: "+testIncidentURL); has != (tc.url != "") {
				t.Errorf("link presence = %v for url %q:\n%s", has, tc.url, data)
			}
			if !strings.Contains(data, "Events: 5") {
				t.Errorf("existing body fields missing:\n%s", data)
			}
		})
	}
}

func TestLogNotifierIncludesIncident(t *testing.T) {
	for _, tc := range []struct{ name, url string }{{"with link", testIncidentURL}, {"without link", ""}} {
		t.Run(tc.name, func(t *testing.T) {
			lg, buf := captureLogs()
			if err := (LogNotifier{Logger: lg}).Notify(context.Background(), incidentNotification(tc.url)); err != nil {
				t.Fatal(err)
			}
			logs := buf.String()
			if !strings.Contains(logs, "incident_id="+testIncidentID) {
				t.Fatalf("log lacks incident_id: %s", logs)
			}
			if has := strings.Contains(logs, "incident_url="); has != (tc.url != "") {
				t.Fatalf("incident_url presence = %v for %q: %s", has, tc.url, logs)
			}
		})
	}
}

func TestEngineNotificationCarriesIncident(t *testing.T) {
	for _, tc := range []struct{ name, public, wantSuffix string }{
		{"no public url", "", ""},
		{"public url", "https://audit.example.com", "https://audit.example.com/?view=alarms&incident="},
		{"public url trailing slash", "https://audit.example.com/", "https://audit.example.com/?view=alarms&incident="},
	} {
		t.Run(tc.name, func(t *testing.T) {
			ctx := context.Background()
			f := newFixture(t)
			f.rule("log", "", true)
			f.failures("alice", "i1", 5, now.Add(-time.Second))
			rec := &recorder{}
			e := engine(f, rec)
			e.PublicURL = tc.public
			if err := e.Evaluate(ctx, now); err != nil {
				t.Fatal(err)
			}
			incs, err := f.s.ListIncidents(ctx, "")
			if err != nil || len(incs) != 1 || len(rec.ns) != 1 {
				t.Fatalf("incidents = %v (err %v) notifications = %d", incs, err, len(rec.ns))
			}
			got := rec.ns[0]
			if got.IncidentID != incs[0].ID || got.IncidentID == "" {
				t.Fatalf("IncidentID = %q, want %q", got.IncidentID, incs[0].ID)
			}
			want := ""
			if tc.wantSuffix != "" {
				want = tc.wantSuffix + incs[0].ID
			}
			if got.IncidentURL != want {
				t.Fatalf("IncidentURL = %q, want %q", got.IncidentURL, want)
			}
		})
	}
}
