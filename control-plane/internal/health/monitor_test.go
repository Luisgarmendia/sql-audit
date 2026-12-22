package health_test

import (
	"context"
	"errors"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

type fakeNotifier struct {
	mu   sync.Mutex
	sent []rules.Notification
	err  error
}

func (f *fakeNotifier) Notify(_ context.Context, n rules.Notification) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.err != nil {
		return f.err
	}
	f.sent = append(f.sent, n)
	return nil
}

func (f *fakeNotifier) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.sent)
}

type monitorEnv struct {
	t    *testing.T
	st   *store.Store
	now  time.Time
	fake *fakeNotifier
}

func newMonitorEnv(t *testing.T) *monitorEnv {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "m.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	e := &monitorEnv{t: t, st: st, now: time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC), fake: &fakeNotifier{}}
	if err := st.UpsertAgent(context.Background(), "ag1", "inst-1", "1.0", e.now); err != nil {
		t.Fatal(err)
	}
	return e
}

func (e *monitorEnv) monitor(publicURL string) *health.Monitor {
	return &health.Monitor{
		Store:     e.st,
		Notifiers: map[string]rules.Notifier{"webhook": e.fake},
		PublicURL: publicURL,
		Now:       func() time.Time { return e.now },
	}
}

func (e *monitorEnv) channel(channel, target string) {
	e.t.Helper()
	if err := e.st.SaveHealthNotify(context.Background(), store.HealthNotify{Channel: channel, Target: target}); err != nil {
		e.t.Fatal(err)
	}
}

// report stores a health report for ag1 and keeps the agent online.
func (e *monitorEnv) report(items ...store.AuditHealth) {
	e.t.Helper()
	ctx := context.Background()
	if err := e.st.TouchAgent(ctx, "ag1", "inst-1", e.now); err != nil {
		e.t.Fatal(err)
	}
	if err := e.st.ReplaceAgentAuditHealth(ctx, "ag1", items, e.now); err != nil {
		e.t.Fatal(err)
	}
}

func (e *monitorEnv) advance() { e.now = e.now.Add(time.Minute) }

func okAudit() store.AuditHealth { return started() }

func warnAudit() store.AuditHealth {
	return with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(gb) })
}

func critAudit() store.AuditHealth {
	return with(func(a *store.AuditHealth) { a.Enabled = ptr(false) })
}

func TestMonitorTransitions(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel("webhook", "https://hooks.example.com/h")
	m := e.monitor("https://audit.example.com/")
	steps := []struct {
		name     string
		audits   []store.AuditHealth
		wantSent int // cumulative
	}{
		{"first ok report is only a baseline", []store.AuditHealth{okAudit()}, 0},
		{"ok to warn sends", []store.AuditHealth{warnAudit()}, 1},
		{"warn to warn does not repeat", []store.AuditHealth{warnAudit()}, 1},
		{"warn to critical sends", []store.AuditHealth{critAudit()}, 2},
		{"critical to critical does not repeat", []store.AuditHealth{critAudit()}, 2},
		{"critical to ok sends a recovery", []store.AuditHealth{okAudit()}, 3},
		{"ok to ok does not repeat", []store.AuditHealth{okAudit()}, 3},
		{"no data is unknown and never sends", nil, 3},
	}
	for _, s := range steps {
		e.advance()
		e.report(s.audits...)
		if err := m.Check(ctx); err != nil {
			t.Fatalf("%s: %v", s.name, err)
		}
		if got := e.fake.count(); got != s.wantSent {
			t.Fatalf("%s: sent = %d, want %d", s.name, got, s.wantSent)
		}
	}
	// unknown must not disturb the baseline: ok again stays silent.
	e.advance()
	e.report(okAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 3 {
		t.Fatalf("ok after unknown: sent = %d, err %v", e.fake.count(), err)
	}
}

func TestMonitorMessageContent(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel("webhook", "https://hooks.example.com/h")
	m := e.monitor("https://audit.example.com/")
	e.report(okAudit())
	if err := m.Check(ctx); err != nil {
		t.Fatal(err)
	}
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil {
		t.Fatal(err)
	}
	if e.fake.count() != 1 {
		t.Fatalf("sent = %d", e.fake.count())
	}
	n := e.fake.sent[0]
	text := n.Subject + "\n" + strings.Join(n.Lines, "\n")
	for _, want := range []string{"inst-1", "critical", "deshabilitada"} {
		if !strings.Contains(text, want) {
			t.Errorf("message lacks %q: %s", want, text)
		}
	}
	if n.Rule.NotifyChannel != "webhook" || n.Rule.NotifyTarget != "https://hooks.example.com/h" {
		t.Errorf("rule = %+v", n.Rule)
	}
	if n.IncidentURL != "https://audit.example.com/?view=agents" {
		t.Errorf("link = %q", n.IncidentURL)
	}
	e.advance()
	e.report(okAudit())
	if err := m.Check(ctx); err != nil {
		t.Fatal(err)
	}
	rec := e.fake.sent[1]
	if text := rec.Subject + "\n" + strings.Join(rec.Lines, "\n"); !strings.Contains(text, "inst-1") || !strings.Contains(text, "ok") {
		t.Errorf("recovery message = %s", text)
	}
	// Without a public URL there is no link.
	e2 := newMonitorEnv(t)
	e2.channel("webhook", "https://hooks.example.com/h")
	m2 := e2.monitor("")
	e2.report(critAudit())
	if err := m2.Check(ctx); err != nil || e2.fake.count() != 1 || e2.fake.sent[0].IncidentURL != "" {
		t.Fatalf("no public url: sent %d err %v", e2.fake.count(), err)
	}
}

func TestMonitorRestartDoesNotResend(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel("webhook", "https://hooks.example.com/h")
	e.report(critAudit())
	if err := e.monitor("").Check(ctx); err != nil || e.fake.count() != 1 {
		t.Fatalf("first run: sent %d err %v", e.fake.count(), err)
	}
	// A new Monitor over the same store is a restarted daemon.
	e.advance()
	e.report(critAudit())
	if err := e.monitor("").Check(ctx); err != nil || e.fake.count() != 1 {
		t.Fatalf("after restart: sent %d err %v", e.fake.count(), err)
	}
}

func TestMonitorChannelNoneUpdatesStateWithoutSending(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	m := e.monitor("")
	e.report(critAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 0 {
		t.Fatalf("none: sent %d err %v", e.fake.count(), err)
	}
	state, err := e.st.ListAgentHealthState(ctx)
	if err != nil || state["ag1"].Status != health.StatusCritical || state["ag1"].NotifiedAt != nil {
		t.Fatalf("state = %+v, %v", state, err)
	}
	// Enabling a channel later does not announce the already recorded status.
	e.channel("webhook", "https://hooks.example.com/h")
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 0 {
		t.Fatalf("after enabling: sent %d err %v", e.fake.count(), err)
	}
}

func TestMonitorFailedSendIsRetried(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel("webhook", "https://hooks.example.com/h")
	m := e.monitor("")
	e.report(critAudit())
	e.fake.err = errors.New("boom")
	if err := m.Check(ctx); err == nil {
		t.Fatal("expected the delivery error")
	}
	if state, _ := e.st.ListAgentHealthState(ctx); len(state) != 0 {
		t.Fatalf("failed send recorded state %+v", state)
	}
	e.fake.err = nil
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 1 {
		t.Fatalf("retry: sent %d err %v", e.fake.count(), err)
	}
}

func TestMonitorSkipsRevokedAgents(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel("webhook", "https://hooks.example.com/h")
	e.report(critAudit())
	if err := e.st.RevokeInstance(ctx, "inst-1", "test", e.now); err != nil {
		t.Fatal(err)
	}
	if err := e.monitor("").Check(ctx); err != nil || e.fake.count() != 0 {
		t.Fatalf("revoked: sent %d err %v", e.fake.count(), err)
	}
}

func TestMonitorOfflineAgentKeepsState(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel("webhook", "https://hooks.example.com/h")
	m := e.monitor("")
	lagging := with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(20 * 60)) })
	steps := []struct {
		name     string
		run      func()
		wantSent int // cumulative
		want     string
	}{
		{"lag while online warns", func() { e.advance(); e.report(lagging) }, 1, health.StatusWarn},
		{"offline: lag is ignored but nothing is sent", func() { e.now = e.now.Add(health.OnlineWindow + time.Minute) }, 1, health.StatusWarn},
		{"still offline later", func() { e.advance() }, 1, health.StatusWarn},
		{"back online still lagging does not repeat", func() { e.advance(); e.report(lagging) }, 1, health.StatusWarn},
		{"offline again", func() { e.now = e.now.Add(health.OnlineWindow + time.Minute) }, 1, health.StatusWarn},
		{"back online healthy recovers", func() { e.advance(); e.report(okAudit()) }, 2, health.StatusOK},
	}
	for _, s := range steps {
		s.run()
		if err := m.Check(ctx); err != nil {
			t.Fatalf("%s: %v", s.name, err)
		}
		if got := e.fake.count(); got != s.wantSent {
			t.Fatalf("%s: sent = %d, want %d", s.name, got, s.wantSent)
		}
		if st, _ := e.st.ListAgentHealthState(ctx); st["ag1"].Status != s.want {
			t.Fatalf("%s: state = %q, want %q", s.name, st["ag1"].Status, s.want)
		}
	}
}
