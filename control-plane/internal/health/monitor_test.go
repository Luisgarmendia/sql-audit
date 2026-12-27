package health_test

import (
	"bytes"
	"context"
	"encoding/json"
	"net"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

// hookPayload is the part of the webhook body the tests read.
type hookPayload struct {
	Rule        string   `json:"rule"`
	Subject     string   `json:"subject"`
	Lines       []string `json:"lines"`
	IncidentURL string   `json:"incident_url"`
}

// fakeHook is a webhook endpoint recording what the monitor delivers.
type fakeHook struct {
	mu   sync.Mutex
	sent []hookPayload
	fail bool
	srv  *httptest.Server
}

func newFakeHook(t *testing.T) *fakeHook {
	t.Helper()
	f := &fakeHook{}
	f.srv = httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		f.mu.Lock()
		defer f.mu.Unlock()
		if f.fail {
			w.WriteHeader(http.StatusInternalServerError)
			return
		}
		var p hookPayload
		_ = json.NewDecoder(r.Body).Decode(&p)
		f.sent = append(f.sent, p)
	}))
	t.Cleanup(f.srv.Close)
	return f
}

func (f *fakeHook) count() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.sent)
}

func (f *fakeHook) setFail(v bool) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.fail = v
}

var testKey = bytes.Repeat([]byte{3}, 32)

type monitorEnv struct {
	t    *testing.T
	st   *store.Store
	now  time.Time
	fake *fakeHook
}

func newMonitorEnv(t *testing.T) *monitorEnv {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "m.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	e := &monitorEnv{t: t, st: st, now: time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC), fake: newFakeHook(t)}
	if err := st.UpsertAgent(context.Background(), "ag1", "inst-1", "1.0", e.now); err != nil {
		t.Fatal(err)
	}
	return e
}

func (e *monitorEnv) monitor(publicURL string) *health.Monitor {
	d := rules.NewDeliverer(nil)
	d.Client = &http.Client{Timeout: 5 * time.Second, Transport: &http.Transport{DialContext: (&net.Dialer{}).DialContext}}
	d.Backoff = []time.Duration{time.Millisecond}
	return &health.Monitor{
		Store:     e.st,
		Router:    &rules.Router{Store: e.st, Deliverer: d, MasterKey: testKey, Now: func() time.Time { return e.now }},
		PublicURL: publicURL,
		Now:       func() time.Time { return e.now },
	}
}

// newChannel creates a webhook channel pointing at url.
func (e *monitorEnv) newChannel(name, url string) store.NotificationChannel {
	e.t.Helper()
	ch, err := e.st.CreateNotificationChannel(context.Background(), testKey,
		store.NotificationChannel{Name: name, Type: store.ChannelWebhook, URL: url}, e.now)
	if err != nil {
		e.t.Fatal(err)
	}
	return ch
}

// channel makes the fake webhook the only health notification channel.
func (e *monitorEnv) channel() store.NotificationChannel {
	e.t.Helper()
	ch := e.newChannel("Health hook", e.fake.srv.URL)
	if err := e.st.SaveHealthChannelIDs(context.Background(), []string{ch.ID}); err != nil {
		e.t.Fatal(err)
	}
	return ch
}

func (e *monitorEnv) deliveries() []store.NotificationDelivery {
	e.t.Helper()
	got, _, err := e.st.ListNotificationDeliveries(context.Background(), store.DeliveryFilter{Limit: 500})
	if err != nil {
		e.t.Fatal(err)
	}
	return got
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

// storedStatus is the status of a stored state, without its reason codes.
func storedStatus(st store.AgentHealthState) string {
	status, _, _ := strings.Cut(st.Status, "|")
	return status
}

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
	e.channel()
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
	e.channel()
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
	if n.Rule != "audit_health" {
		t.Errorf("rule = %q", n.Rule)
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
	e2.channel()
	m2 := e2.monitor("")
	e2.report(critAudit())
	if err := m2.Check(ctx); err != nil || e2.fake.count() != 1 || e2.fake.sent[0].IncidentURL != "" {
		t.Fatalf("no public url: sent %d err %v", e2.fake.count(), err)
	}
}

func TestMonitorRestartDoesNotResend(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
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
	if err != nil || storedStatus(state["ag1"]) != health.StatusCritical || state["ag1"].NotifiedAt != nil {
		t.Fatalf("state = %+v, %v", state, err)
	}
	// Enabling a channel later does not announce the already recorded status.
	e.channel()
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 0 {
		t.Fatalf("after enabling: sent %d err %v", e.fake.count(), err)
	}
}

func TestMonitorFailedSendIsRetried(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
	m := e.monitor("")
	e.report(critAudit())
	e.fake.setFail(true)
	if err := m.Check(ctx); err == nil {
		t.Fatal("expected the delivery error")
	}
	if state, _ := e.st.ListAgentHealthState(ctx); len(state) != 0 {
		t.Fatalf("failed send recorded state %+v", state)
	}
	e.fake.setFail(false)
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 1 {
		t.Fatalf("retry: sent %d err %v", e.fake.count(), err)
	}
}

func TestMonitorSkipsRevokedAgents(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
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
	e.channel()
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
		if st, _ := e.st.ListAgentHealthState(ctx); storedStatus(st["ag1"]) != s.want {
			t.Fatalf("%s: state = %q, want %q", s.name, st["ag1"].Status, s.want)
		}
	}
}

func TestMonitorOfflineAgentCriticalSequence(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
	m := e.monitor("")
	lagging := with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(20 * 60)) })
	steps := []struct {
		name     string
		run      func()
		wantSent int // cumulative
		want     string
	}{
		{"online ok is a baseline", func() { e.advance(); e.report(okAudit()) }, 0, health.StatusOK},
		{"offline 6 min sends critical once", func() { e.now = e.now.Add(6 * time.Minute) }, 1, health.StatusCritical},
		{"still offline does not repeat", func() { e.now = e.now.Add(3 * time.Minute) }, 1, health.StatusCritical},
		{"back online healthy recovers", func() { e.advance(); e.report(okAudit()) }, 2, health.StatusOK},
		{"offline again sends critical", func() { e.now = e.now.Add(6 * time.Minute) }, 3, health.StatusCritical},
		{"back online with lag warns", func() { e.advance(); e.report(lagging) }, 4, health.StatusWarn},
	}
	for _, s := range steps {
		s.run()
		if err := m.Check(ctx); err != nil {
			t.Fatalf("%s: %v", s.name, err)
		}
		if got := e.fake.count(); got != s.wantSent {
			t.Fatalf("%s: sent = %d, want %d", s.name, got, s.wantSent)
		}
		if st, _ := e.st.ListAgentHealthState(ctx); storedStatus(st["ag1"]) != s.want {
			t.Fatalf("%s: state = %q, want %q", s.name, st["ag1"].Status, s.want)
		}
	}
	if !strings.Contains(strings.Join(e.fake.sent[0].Lines, "\n"), "Agente sin reportar desde hace 6 min") {
		t.Fatalf("offline message lines = %v", e.fake.sent[0].Lines)
	}
}

func TestMonitorDeliversToEveryChannelAndRecordsHealthDeliveries(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	second := newFakeHook(t)
	a := e.newChannel("A", e.fake.srv.URL)
	b := e.newChannel("B", second.srv.URL)
	off := e.newChannel("Off", e.fake.srv.URL+"/off")
	if _, err := e.st.SetNotificationChannelEnabled(ctx, off.ID, false, e.now); err != nil {
		t.Fatal(err)
	}
	if err := e.st.SaveHealthChannelIDs(ctx, []string{a.ID, b.ID, off.ID}); err != nil {
		t.Fatal(err)
	}
	e.report(critAudit())
	if err := e.monitor("").Check(ctx); err != nil {
		t.Fatal(err)
	}
	if e.fake.count() != 1 || second.count() != 1 {
		t.Fatalf("sent a=%d b=%d, want 1 and 1 (disabled channel skipped)", e.fake.count(), second.count())
	}
	byChannel := map[string]store.NotificationDelivery{}
	for _, d := range e.deliveries() {
		if d.Source != "health" || d.SourceID != "ag1" {
			t.Fatalf("delivery source = %+v, want health/ag1", d)
		}
		byChannel[d.ChannelID] = d
	}
	if len(byChannel) != 3 || byChannel[a.ID].Status != "sent" || byChannel[b.ID].Status != "sent" || byChannel[off.ID].Status != "suppressed" {
		t.Fatalf("deliveries = %+v", byChannel)
	}
	if st, _ := e.st.ListAgentHealthState(ctx); st["ag1"].NotifiedAt == nil {
		t.Fatalf("state not marked notified: %+v", st)
	}
}

func TestMonitorFailureIsRecordedWithoutLeakingTheURL(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.fake.setFail(true)
	ch := e.newChannel("Hook", e.fake.srv.URL+"/SECRETTOKEN")
	if err := e.st.SaveHealthChannelIDs(ctx, []string{ch.ID}); err != nil {
		t.Fatal(err)
	}
	e.report(critAudit())
	err := e.monitor("").Check(ctx)
	if err == nil || strings.Contains(err.Error(), "SECRETTOKEN") {
		t.Fatalf("check err = %v, want a failure without the token", err)
	}
	ds := e.deliveries()
	if len(ds) != 1 || ds[0].Status != "failed" || ds[0].Category != "http_5xx" || ds[0].Attempts != 3 ||
		strings.Contains(ds[0].Message, "SECRETTOKEN") {
		t.Fatalf("deliveries = %+v", ds)
	}
}

func TestMonitorOnlyDisabledChannelsAreSuppressedAndNotRetried(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	ch := e.channel()
	if _, err := e.st.SetNotificationChannelEnabled(ctx, ch.ID, false, e.now); err != nil {
		t.Fatal(err)
	}
	m := e.monitor("")
	e.report(critAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 0 {
		t.Fatalf("check: sent %d err %v", e.fake.count(), err)
	}
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil {
		t.Fatal(err)
	}
	if ds := e.deliveries(); len(ds) != 1 || ds[0].Status != "suppressed" {
		t.Fatalf("deliveries = %+v, want one suppressed (no resend every minute)", ds)
	}
}

func TestMonitorNotifiesDriftTransitionOnce(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
	m := e.monitor("")
	cats, err := e.st.ListInstanceCategories(ctx)
	if err != nil {
		t.Fatal(err)
	}
	good := fullState(cats["inst-1"])
	bad := fullState(cats["inst-1"])
	bad.ServerSpecs[0].Enabled = false
	steps := []struct {
		name     string
		state    store.SpecState
		wantSent int // cumulative
		want     string
	}{
		{"baseline ok", good, 0, health.StatusOK},
		{"drift is critical and notified", bad, 1, health.StatusCritical},
		{"drift persisting is not repeated", bad, 1, health.StatusCritical},
		{"fixed drift recovers", good, 2, health.StatusOK},
	}
	for _, s := range steps {
		e.advance()
		e.report(okAudit())
		if err := e.st.ReplaceAgentSpecState(ctx, "ag1", s.state, e.now); err != nil {
			t.Fatal(err)
		}
		if err := m.Check(ctx); err != nil {
			t.Fatalf("%s: %v", s.name, err)
		}
		if got := e.fake.count(); got != s.wantSent {
			t.Fatalf("%s: sent = %d, want %d", s.name, got, s.wantSent)
		}
		if st, _ := e.st.ListAgentHealthState(ctx); storedStatus(st["ag1"]) != s.want {
			t.Fatalf("%s: state = %q, want %q", s.name, st["ag1"].Status, s.want)
		}
	}
	if got := e.fake.sent[0].Lines; !strings.Contains(strings.Join(got, "\n"), "La especificación SqlAuditPlatform_Server está deshabilitada") {
		t.Fatalf("lines = %v", got)
	}
}

// Health notifications show their time in the platform zone and name it.
func TestMonitorNotificationUsesThePlatformZone(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	if err := e.st.SaveTimeZone(ctx, "Asia/Kolkata"); err != nil {
		t.Fatal(err)
	}
	var card bytes.Buffer
	hook := httptest.NewServer(http.HandlerFunc(func(_ http.ResponseWriter, r *http.Request) {
		_, _ = card.ReadFrom(r.Body)
	}))
	defer hook.Close()
	ch, err := e.st.CreateNotificationChannel(ctx, testKey,
		store.NotificationChannel{Name: "teams", Type: store.ChannelTeams, URL: hook.URL}, e.now)
	if err != nil {
		t.Fatal(err)
	}
	if err := e.st.SaveHealthChannelIDs(ctx, []string{ch.ID}); err != nil {
		t.Fatal(err)
	}
	e.report(warnAudit())
	if err := e.monitor("").Check(ctx); err != nil {
		t.Fatal(err)
	}
	if want := "2026-05-01 17:30:00 Asia/Kolkata (UTC+05:30)"; !strings.Contains(card.String(), want) {
		t.Fatalf("notification = %s, want time %q", card.String(), want)
	}
}

// While the status stays the same, only a kind of reason not yet announced in
// this episode notifies; changing numbers and coming-and-going kinds do not.
func TestMonitorNotifiesNewKindsOfReason(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
	disabled := critAudit()
	diskFull := func(free int64) store.AuditHealth {
		return with(func(a *store.AuditHealth) { a.Enabled = ptr(false); a.DiskFreeBytes = ptr(free) })
	}
	readError := with(func(a *store.AuditHealth) { a.LastErrorMessage = ptr("boom") })
	steps := []struct {
		name     string
		audit    store.AuditHealth
		wantSent int // cumulative
	}{
		{"disabled", disabled, 1},
		{"disk also full is a new problem", diskFull(1 << 20), 2},
		{"the number changes", diskFull(2 << 20), 2},
		{"disk recovers, still disabled", disabled, 2},
		{"disk full again in the same episode", diskFull(1 << 20), 2},
		{"read error instead is new", readError, 3},
		{"back to disabled", disabled, 3},
		{"recovery", okAudit(), 4},
		{"a new episode", disabled, 5},
	}
	for _, s := range steps {
		e.advance()
		e.report(s.audit)
		// A new Monitor each time: the state must survive restarts.
		if err := e.monitor("").Check(ctx); err != nil {
			t.Fatalf("%s: %v", s.name, err)
		}
		if got := e.fake.count(); got != s.wantSent {
			t.Fatalf("%s: sent = %d, want %d", s.name, got, s.wantSent)
		}
	}
	text := strings.Join(e.fake.sent[1].Lines, "\n")
	if !strings.Contains(text, "nuevo problema") || !strings.Contains(text, "Poco espacio en disco") {
		t.Fatalf("new problem message = %s", text)
	}
}

func TestMonitorAuditNoticeAndLaterReadErrorNotify(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
	m := e.monitor("")
	notice := "1 registro de auditoría ilegible"
	withNotice := with(func(a *store.AuditHealth) {
		a.Enabled = ptr(false)
		a.Notice = notice
	})
	withReadError := with(func(a *store.AuditHealth) {
		a.Enabled = ptr(false)
		a.Notice = notice
		a.LastErrorMessage = ptr("boom")
	})
	e.report(withNotice)
	if err := m.Check(ctx); err != nil || e.fake.count() != 1 {
		t.Fatalf("notice: sent %d err %v, want 1", e.fake.count(), err)
	}
	state, err := e.st.ListAgentHealthState(ctx)
	if err != nil || state["ag1"].Status != "critical|audit_disabled,audit_notice" {
		t.Fatalf("state after notice = %+v, %v; want critical with audit_notice recorded", state, err)
	}
	if text := strings.Join(e.fake.sent[0].Lines, "\n"); !strings.Contains(text, "Aviso de lectura de auditoría: "+notice) {
		t.Fatalf("notice notification lines = %q", text)
	}

	// A later real read error within ten minutes is a new reason and notifies again.
	e.advance()
	e.report(withReadError)
	if err := m.Check(ctx); err != nil || e.fake.count() != 2 {
		t.Fatalf("read error: sent %d err %v, want 2", e.fake.count(), err)
	}
	state, err = e.st.ListAgentHealthState(ctx)
	if err != nil || state["ag1"].Status != "critical|audit_disabled,audit_notice,read_error" {
		t.Fatalf("state after read error = %+v, %v; want read_error recorded between the existing reasons", state, err)
	}
	text := strings.Join(e.fake.sent[1].Lines, "\n")
	if !strings.Contains(text, "Error al leer los archivos de auditoría (boom)") {
		t.Fatalf("read error notification lines = %q", text)
	}
	if !strings.Contains(text, "nuevo problema") {
		t.Fatalf("read error notification = %q, want new problem marker", text)
	}

	// The same reasons do not repeat in the same episode.
	e.advance()
	e.report(withReadError)
	if err := m.Check(ctx); err != nil || e.fake.count() != 2 {
		t.Fatalf("repeat: sent %d err %v, want 2", e.fake.count(), err)
	}
}

func TestMonitorNewKindIsRetriedAndOldStateIsNotResent(t *testing.T) {
	ctx := context.Background()
	e := newMonitorEnv(t)
	e.channel()
	// State written by a version that stored only the status.
	if err := e.st.SaveAgentHealthState(ctx, store.AgentHealthState{AgentID: "ag1", Status: health.StatusCritical, ChangedAt: e.now}); err != nil {
		t.Fatal(err)
	}
	m := e.monitor("")
	e.advance()
	e.report(critAudit())
	if err := m.Check(ctx); err != nil || e.fake.count() != 0 {
		t.Fatalf("after upgrade: sent %d err %v", e.fake.count(), err)
	}
	both := with(func(a *store.AuditHealth) { a.Enabled = ptr(false); a.LastErrorMessage = ptr("boom") })
	e.fake.setFail(true)
	e.advance()
	e.report(both)
	if err := m.Check(ctx); err == nil {
		t.Fatal("expected the delivery error")
	}
	e.fake.setFail(false)
	e.advance()
	e.report(both)
	if err := m.Check(ctx); err != nil || e.fake.count() != 1 {
		t.Fatalf("retry: sent %d err %v", e.fake.count(), err)
	}
}
