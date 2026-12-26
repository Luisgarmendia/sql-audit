package rules

import (
	"bytes"
	"context"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

var routeKey = bytes.Repeat([]byte{9}, 32)

// router returns a Router over the fixture store with a short retry backoff
// and the fixed test clock.
func (f *fixture) router(smtp *SMTPSettings, log *slog.Logger) *Router {
	f.t.Helper()
	d := NewDeliverer(smtp)
	d.Client = loopbackHTTPClient()
	d.Backoff = []time.Duration{time.Millisecond}
	return &Router{Store: f.s, Deliverer: d, MasterKey: routeKey, Logger: log, Now: func() time.Time { return now }}
}

// channel creates a channel: target is the URL, or the address list for email.
func (f *fixture) channel(typ, name, target string) store.NotificationChannel {
	f.t.Helper()
	ch := store.NotificationChannel{Name: name, Type: typ}
	if typ == store.ChannelEmail {
		ch.Recipients = strings.Split(target, ",")
	} else {
		ch.URL = target
	}
	out, err := f.s.CreateNotificationChannel(context.Background(), routeKey, ch, now)
	if err != nil {
		f.t.Fatal(err)
	}
	return out
}

func (f *fixture) link(r store.AlarmRule, chs ...store.NotificationChannel) {
	f.t.Helper()
	ids := make([]string, 0, len(chs))
	for _, c := range chs {
		ids = append(ids, c.ID)
	}
	if err := f.s.SetRuleChannels(context.Background(), r.ID, ids); err != nil {
		f.t.Fatal(err)
	}
}

func (f *fixture) deliveries() []store.NotificationDelivery {
	f.t.Helper()
	got, _, err := f.s.ListNotificationDeliveries(context.Background(), store.DeliveryFilter{Limit: 500})
	if err != nil {
		f.t.Fatal(err)
	}
	return got
}

func countingServer(t *testing.T, status int) (*httptest.Server, *atomic.Int32) {
	t.Helper()
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(status)
	}))
	t.Cleanup(srv.Close)
	return srv, &hits
}

func TestEngineDeliversToEveryEnabledChannelAndRecordsOnce(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	a, aHits := countingServer(t, http.StatusOK)
	b, bHits := countingServer(t, http.StatusOK)
	off, offHits := countingServer(t, http.StatusOK)
	r := f.rule("log", "", true)
	chA := f.channel(store.ChannelWebhook, "A", a.URL)
	chB := f.channel(store.ChannelSlack, "B", b.URL)
	chOff := f.channel(store.ChannelWebhook, "Off", off.URL)
	if _, err := f.s.SetNotificationChannelEnabled(ctx, chOff.ID, false, now); err != nil {
		t.Fatal(err)
	}
	f.link(r, chA, chB, chOff)
	f.failures("alice", "i1", 5, now.Add(-time.Second))

	if err := NewEngine(f.s, f.router(nil, nil)).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if aHits.Load() != 1 || bHits.Load() != 1 || offHits.Load() != 0 {
		t.Fatalf("hits a=%d b=%d off=%d, want 1 1 0", aHits.Load(), bHits.Load(), offHits.Load())
	}
	incs, _ := f.s.ListIncidents(ctx, "")
	if len(incs) != 1 || incs[0].NotifiedAt == nil {
		t.Fatalf("incidents = %+v, want notified", incs)
	}
	ds := f.deliveries()
	if len(ds) != 3 {
		t.Fatalf("deliveries = %+v, want exactly one per channel", ds)
	}
	byChannel := map[string]store.NotificationDelivery{}
	for _, d := range ds {
		byChannel[d.ChannelID] = d
		if d.Source != "alarm" || d.SourceID != incs[0].ID {
			t.Fatalf("delivery source = %+v, want alarm/%s", d, incs[0].ID)
		}
	}
	if d := byChannel[chA.ID]; d.Status != "sent" || d.Category != "ok" || d.Attempts != 1 {
		t.Fatalf("A = %+v", d)
	}
	if d := byChannel[chOff.ID]; d.Status != "suppressed" || d.Category != "disabled" || d.Attempts != 0 {
		t.Fatalf("disabled = %+v", d)
	}
}

func TestEngineFailureRecordsResultMessageOnly(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	var calls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		calls.Add(1)
		w.WriteHeader(http.StatusInternalServerError)
	}))
	defer srv.Close()
	token := srv.URL + "/services/SECRETTOKEN"
	r := f.rule("log", "", true)
	f.link(r, f.channel(store.ChannelWebhook, "Hook", token))
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	log, logBuf := captureLogs()
	if err := NewEngine(f.s, f.router(nil, log)).Evaluate(ctx, now); err != nil {
		t.Fatalf("evaluate: %v", err)
	}
	if calls.Load() != 3 {
		t.Fatalf("attempts = %d, want 3", calls.Load())
	}
	if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 1 || inc[0].NotifiedAt != nil {
		t.Fatalf("incidents = %+v, want not notified", inc)
	}
	ds := f.deliveries()
	if len(ds) != 1 || ds[0].Status != "failed" || ds[0].Category != "http_5xx" || ds[0].Attempts != 3 ||
		ds[0].Message != "endpoint answered HTTP 500" {
		t.Fatalf("deliveries = %+v", ds)
	}
	for _, text := range []string{ds[0].Message, ds[0].Category, logBuf.String()} {
		if strings.Contains(text, "SECRETTOKEN") || strings.Contains(text, "127.0.0.1") {
			t.Fatalf("channel URL leaked: %s", text)
		}
	}
	if strings.Count(logBuf.String(), "notify failed") != 1 {
		t.Fatalf("log = %s", logBuf.String())
	}
}

func TestEngineEmailFailureNeverLeaksSMTPDetails(t *testing.T) {
	ctx := context.Background()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	host, portStr, _ := net.SplitHostPort(ln.Addr().String())
	_ = ln.Close() // nothing listens: connection refused
	port := 0
	for _, c := range portStr {
		port = port*10 + int(c-'0')
	}
	const password = "super-secret-smtp-password"
	f := newFixture(t)
	r := f.rule("log", "", true)
	f.link(r, f.channel(store.ChannelEmail, "Mail", "ops@example.com"))
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	log, logBuf := captureLogs()
	smtp := NewSMTPSettings(SMTPConfig{Host: host, Port: port, User: "alerts@example.com", Password: password, From: "alerts@example.com", TLS: "none"})
	if err := NewEngine(f.s, f.router(smtp, log)).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	ds := f.deliveries()
	if len(ds) != 1 || ds[0].Status != "failed" || ds[0].Category != "smtp_connection" || ds[0].Message != "SMTP connection failed" {
		t.Fatalf("deliveries = %+v", ds)
	}
	if strings.Contains(logBuf.String(), password) || strings.Contains(ds[0].Message, host) {
		t.Fatalf("leak: log=%s message=%s", logBuf.String(), ds[0].Message)
	}
}

func TestEngineRuleWithoutChannelsOnlyLogs(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("slack", "https://hooks.slack.com/legacy-ignored", true) // legacy columns are no longer read
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	e := NewEngine(f.s, f.router(nil, nil))
	e.LogNotifier = rec
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if rec.count() != 1 || len(f.deliveries()) != 0 {
		t.Fatalf("logged = %d deliveries = %+v", rec.count(), f.deliveries())
	}
	if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 1 || inc[0].NotifiedAt == nil {
		t.Fatalf("incidents = %+v", inc)
	}
}

func TestRouterTestRecordsEvenWhenDisabled(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	srv, hits := countingServer(t, http.StatusOK)
	ch := f.channel(store.ChannelTeams, "Teams", srv.URL)
	if _, err := f.s.SetNotificationChannelEnabled(ctx, ch.ID, false, now); err != nil {
		t.Fatal(err)
	}
	rt := f.router(nil, nil)
	res, err := rt.Test(ctx, ch.ID, Notification{Rule: store.AlarmRule{Name: "t"}, OpenedAt: now, Subject: "Test", Lines: []string{"x"}})
	if err != nil || res.Status != ResultSent || hits.Load() != 1 {
		t.Fatalf("test = %+v, %v, hits %d", res, err, hits.Load())
	}
	ds := f.deliveries()
	if len(ds) != 1 || ds[0].Source != "test" || ds[0].SourceID != ch.ID || ds[0].ChannelID != ch.ID || ds[0].Status != "sent" {
		t.Fatalf("deliveries = %+v", ds)
	}
	if _, err := rt.Test(ctx, "missing", Notification{}); err == nil || len(f.deliveries()) != 1 {
		t.Fatalf("missing channel err = %v deliveries = %d", err, len(f.deliveries()))
	}
}

func TestRouterDeletedChannelIsRecordedAsFailed(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	out := f.router(nil, nil).Send(ctx, SourceHealth, "ag1", []string{"gone"}, Notification{})
	if out != (Outcome{Failed: 1}) {
		t.Fatalf("outcome = %+v", out)
	}
	ds := f.deliveries()
	if len(ds) != 1 || ds[0].ChannelID != "" || ds[0].Status != "failed" || ds[0].Category != "configuration" || ds[0].Source != "health" {
		t.Fatalf("deliveries = %+v", ds)
	}
}

// dataDropSMTP resets the connection right after DATA ends, before answering
// it (the message may be delivered but the client sees a network error); with
// acceptFirst it answers 250 and resets at QUIT instead. It counts the message
// bodies it received.
func dataDropSMTP(t *testing.T, acceptFirst bool) (host string, port int, bodies *atomic.Int32) {
	t.Helper()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = ln.Close() })
	var n atomic.Int32
	var wg sync.WaitGroup
	t.Cleanup(wg.Wait)
	go func() {
		for {
			conn, err := ln.Accept()
			if err != nil {
				return
			}
			wg.Add(1)
			go func() {
				defer wg.Done()
				defer conn.Close()
				buf := make([]byte, 4096)
				var data bool
				var body strings.Builder
				_, _ = io.WriteString(conn, "220 fake ESMTP\r\n")
				for {
					m, err := conn.Read(buf)
					if err != nil {
						return
					}
					chunk := string(buf[:m])
					if data {
						body.WriteString(chunk)
						if strings.HasSuffix(body.String(), "\r\n.\r\n") {
							n.Add(1)
							if acceptFirst {
								_, _ = io.WriteString(conn, "250 queued\r\n")
								data = false
								body.Reset()
								continue
							}
							if tc, ok := conn.(*net.TCPConn); ok {
								_ = tc.SetLinger(0)
							}
							return
						}
						continue
					}
					for _, line := range strings.Split(strings.TrimSpace(chunk), "\r\n") {
						switch {
						case strings.HasPrefix(line, "QUIT") && acceptFirst:
							if tc, ok := conn.(*net.TCPConn); ok {
								_ = tc.SetLinger(0)
							}
							return
						case strings.HasPrefix(line, "EHLO"):
							_, _ = io.WriteString(conn, "250 fake\r\n")
						case strings.HasPrefix(line, "DATA"):
							data = true
							_, _ = io.WriteString(conn, "354 go ahead\r\n")
						default:
							_, _ = io.WriteString(conn, "250 ok\r\n")
						}
					}
				}
			}()
		}
	}()
	h, p, _ := net.SplitHostPort(ln.Addr().String())
	for _, c := range p {
		port = port*10 + int(c-'0')
	}
	return h, port, &n
}

func TestEmailIsNotRetriedAfterDataWasSent(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	host, port, bodies := dataDropSMTP(t, false)
	ch := f.channel(store.ChannelEmail, "Mail", "ops@example.com")
	smtp := NewSMTPSettings(SMTPConfig{Host: host, Port: port, From: "alerts@example.com", TLS: "none"})
	res, err := f.router(smtp, nil).Test(ctx, ch.ID, Notification{Rule: store.AlarmRule{Name: "t"}, OpenedAt: now, Subject: "Test", Lines: []string{"x"}})
	if err != nil {
		t.Fatal(err)
	}
	if res.Status != ResultFailed || res.Attempts != 1 || bodies.Load() != 1 {
		t.Fatalf("result = %+v, bodies received = %d; want one attempt and one body", res, bodies.Load())
	}
}

func TestEmailDroppedAtQuitIsDeliveredOnce(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	host, port, bodies := dataDropSMTP(t, true)
	ch := f.channel(store.ChannelEmail, "Mail", "ops@example.com")
	smtp := NewSMTPSettings(SMTPConfig{Host: host, Port: port, From: "alerts@example.com", TLS: "none"})
	res, err := f.router(smtp, nil).Test(ctx, ch.ID, Notification{Rule: store.AlarmRule{Name: "t"}, OpenedAt: now, Subject: "Test", Lines: []string{"x"}})
	if err != nil {
		t.Fatal(err)
	}
	if res.Status != ResultSent || res.Attempts != 1 || bodies.Load() != 1 {
		t.Fatalf("result = %+v, bodies = %d; want sent once", res, bodies.Load())
	}
}
