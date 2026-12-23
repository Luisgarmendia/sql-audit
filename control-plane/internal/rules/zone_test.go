package rules

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// bodyServer records the request bodies it receives.
func bodyServer(t *testing.T) (*httptest.Server, func() []string) {
	t.Helper()
	var mu sync.Mutex
	var bodies []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		b, _ := io.ReadAll(r.Body)
		mu.Lock()
		bodies = append(bodies, string(b))
		mu.Unlock()
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)
	return srv, func() []string {
		mu.Lock()
		defer mu.Unlock()
		return append([]string(nil), bodies...)
	}
}

// Alarm texts show the platform zone and name it; the webhook's opened_at
// stays UTC.
func TestAlarmNotificationTextsUseThePlatformZone(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	if err := f.s.SaveTimeZone(ctx, "Asia/Kolkata"); err != nil {
		t.Fatal(err)
	}
	hook, hooked := bodyServer(t)
	slack, slacked := bodyServer(t)
	teams, carded := bodyServer(t)
	r := f.rule("log", "", true)
	f.link(r, f.channel(store.ChannelWebhook, "H", hook.URL), f.channel(store.ChannelSlack, "S", slack.URL),
		f.channel(store.ChannelTeams, "T", teams.URL))
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	if err := NewEngine(f.s, f.router(nil, nil)).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	loc, err := time.LoadLocation("Asia/Kolkata")
	if err != nil {
		t.Fatal(err)
	}
	local := now.In(loc).Format("2006-01-02 15:04:05") + " Asia/Kolkata (UTC+05:30)"
	for name, got := range map[string][]string{"slack": slacked(), "teams": carded()} {
		if len(got) != 1 || !strings.Contains(got[0], local) || strings.Contains(got[0], now.UTC().Format(time.RFC3339)) {
			t.Errorf("%s = %q, want time %q", name, got, local)
		}
	}
	var payload map[string]any
	if got := hooked(); len(got) != 1 || json.Unmarshal([]byte(got[0]), &payload) != nil || payload["opened_at"] != now.UTC().Format(time.RFC3339) {
		t.Errorf("webhook = %q, want UTC opened_at", got)
	}

	// The email bodies of the same notification.
	n := Notification{Rule: r, GroupKey: "{}", OpenedAt: now, Location: loc}
	if text := renderEmailText(n); !strings.Contains(text, "Opened at: "+local) {
		t.Errorf("email text = %s", text)
	}
	if html := renderEmailHTML(n); !strings.Contains(html, ">"+local+"<") {
		t.Errorf("email html misses %q:\n%s", local, html)
	}
	n.Subject, n.Lines = "Salud", []string{"Estado: warn"}
	if html := renderEmailHTML(n); !strings.Contains(html, "Reportado") || !strings.Contains(html, "Asia/Kolkata") {
		t.Errorf("health email html misses the zone:\n%s", html)
	}
}

func TestContinuingEscalationUsesThePlatformZone(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	hook, hooked := bodyServer(t)
	f.webhookRule(hook.URL, 0)
	e := NewEngine(f.s, f.router(nil, nil))
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	incs, err := f.s.ListIncidents(ctx, "")
	if err != nil || len(incs) != 1 {
		t.Fatalf("incidents = %v %v", incs, err)
	}
	if err := f.s.ResolveIncidentBy(ctx, incs[0].ID, "ana", now); err != nil {
		t.Fatal(err)
	}
	// Keep the group breaching in every window until the escalation is due.
	for at := now.Add(5 * time.Minute); at.Before(now.Add(ContinuingEscalation + 10*time.Minute)); at = at.Add(5 * time.Minute) {
		f.failures("alice", "i1", 5, at.Add(-time.Second))
		if err := e.Evaluate(ctx, at); err != nil {
			t.Fatal(err)
		}
	}
	loc, err := time.LoadLocation("America/Tegucigalpa")
	if err != nil {
		t.Fatal(err)
	}
	want := "desde el cierre (" + now.In(loc).Format("2006-01-02 15:04:05") + " America/Tegucigalpa (UTC-06:00))"
	got := hooked()
	if len(got) != 2 || !strings.Contains(got[1], want) {
		t.Fatalf("escalation = %q, want %q", got, want)
	}
}
