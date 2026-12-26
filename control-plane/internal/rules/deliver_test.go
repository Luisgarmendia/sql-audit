package rules

import (
	"bufio"
	"context"
	"net"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

var fastBackoff = []time.Duration{time.Millisecond, time.Millisecond}

// loopbackHTTPClient lets package tests reach httptest servers on 127.0.0.1
// without weakening the production guard installed by the constructors.
func loopbackHTTPClient() *http.Client {
	return &http.Client{Timeout: webhookTimeout, Transport: &http.Transport{DialContext: (&net.Dialer{}).DialContext}}
}

func testDeliverer(smtp *SMTPSettings) *Deliverer {
	d := NewDeliverer(smtp)
	d.Client = loopbackHTTPClient()
	d.Backoff = fastBackoff
	return d
}

var testNotification = Notification{
	Subject: "Test notification", Lines: []string{"Channel: ops"},
	Rule: store.AlarmRule{Name: "ops"}, OpenedAt: time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC),
}

// statusServer answers the scripted statuses in order, then the last one.
func statusServer(t *testing.T, statuses ...int) (*httptest.Server, *atomic.Int32) {
	t.Helper()
	var calls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		i := int(calls.Add(1)) - 1
		w.WriteHeader(statuses[min(i, len(statuses)-1)])
	}))
	t.Cleanup(srv.Close)
	return srv, &calls
}

func TestDeliverRetryPolicyHTTP(t *testing.T) {
	for _, tt := range []struct {
		name         string
		typ          string
		statuses     []int
		wantStatus   string
		wantCategory string
		wantAttempts int
	}{
		{"slack 5xx then ok", store.ChannelSlack, []int{500, 502, 200}, "sent", "ok", 3},
		{"slack 429 then ok", store.ChannelSlack, []int{429, 200}, "sent", "ok", 2},
		{"slack persistent 5xx stops at 3", store.ChannelSlack, []int{503}, "failed", "http_5xx", 3},
		{"slack 4xx fails fast", store.ChannelSlack, []int{404}, "failed", "http_4xx", 1},
		{"slack persistent 429", store.ChannelSlack, []int{429}, "failed", "rate_limited", 3},
		{"teams 5xx then ok", store.ChannelTeams, []int{500, 202}, "sent", "ok", 2},
		{"teams 4xx fails fast", store.ChannelTeams, []int{400}, "failed", "http_4xx", 1},
		{"teams persistent 5xx stops at 3", store.ChannelTeams, []int{500}, "failed", "http_5xx", 3},
		{"webhook 5xx then ok", store.ChannelWebhook, []int{500, 200}, "sent", "ok", 2},
		{"webhook 4xx fails fast", store.ChannelWebhook, []int{403}, "failed", "http_4xx", 1},
		{"webhook keeps 429 permanent", store.ChannelWebhook, []int{429, 200}, "failed", "rate_limited", 1},
	} {
		t.Run(tt.name, func(t *testing.T) {
			srv, calls := statusServer(t, tt.statuses...)
			ch := store.NotificationChannel{ID: "c1", Name: "ops", Type: tt.typ, URL: srv.URL + "/secret-token-path"}
			res, err := testDeliverer(nil).Deliver(context.Background(), ch, testNotification)
			if res.Status != tt.wantStatus || res.Category != tt.wantCategory || res.Attempts != tt.wantAttempts || int(calls.Load()) != tt.wantAttempts {
				t.Fatalf("result = %+v calls=%d err=%v", res, calls.Load(), err)
			}
			if (err == nil) != (tt.wantStatus == "sent") {
				t.Fatalf("err = %v for status %s", err, res.Status)
			}
			if strings.Contains(res.Message, "secret-token-path") || (err != nil && strings.Contains(err.Error(), "secret-token-path")) {
				t.Fatalf("url leaked: %+v %v", res, err)
			}
		})
	}
}

func TestDeliverNetworkErrorIsRetriedAndHidesURL(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) {}))
	url := srv.URL + "/secret-token-path"
	srv.Close() // connection refused from now on
	for _, typ := range []string{store.ChannelSlack, store.ChannelTeams} {
		res, err := testDeliverer(nil).Deliver(context.Background(), store.NotificationChannel{ID: "c", Name: "n", Type: typ, URL: url}, testNotification)
		if res.Status != "failed" || res.Category != "network" || res.Attempts != 3 || err == nil {
			t.Fatalf("%s: result = %+v err=%v", typ, res, err)
		}
		if strings.Contains(res.Message+err.Error(), "secret-token-path") {
			t.Fatalf("%s: url leaked: %+v %v", typ, res, err)
		}
	}
}

func TestDeliverRespectsTotalBudget(t *testing.T) {
	release := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) { <-release }))
	defer srv.Close()
	defer close(release)
	ctx, cancel := context.WithTimeout(context.Background(), 150*time.Millisecond)
	defer cancel()
	start := time.Now()
	res, _ := testDeliverer(nil).Deliver(ctx, store.NotificationChannel{ID: "c", Name: "n", Type: store.ChannelSlack, URL: srv.URL}, testNotification)
	if res.Status != "failed" || res.Category != "timeout" || res.Attempts != 1 || time.Since(start) > 2*time.Second {
		t.Fatalf("result = %+v after %v", res, time.Since(start))
	}
}

func TestDeliverConfigurationErrors(t *testing.T) {
	for _, tt := range []struct {
		name string
		ch   store.NotificationChannel
		smtp *SMTPSettings
		msg  string
	}{
		{"email without smtp", store.NotificationChannel{Type: store.ChannelEmail, Recipients: []string{"a@x.com"}}, nil, "smtp host is not configured"},
		{"email without recipients", store.NotificationChannel{Type: store.ChannelEmail}, NewSMTPSettings(SMTPConfig{Host: "h"}), "email channel has no recipients"},
		{"slack without url", store.NotificationChannel{Type: store.ChannelSlack}, nil, "slack target must be an http or https URL"},
		{"unknown type", store.NotificationChannel{Type: "sms"}, nil, "unsupported channel type"},
	} {
		t.Run(tt.name, func(t *testing.T) {
			res, err := testDeliverer(tt.smtp).Deliver(context.Background(), tt.ch, testNotification)
			if res.Status != "failed" || res.Category != "configuration" || res.Attempts != 0 || res.Message != tt.msg || err == nil {
				t.Fatalf("result = %+v err=%v", res, err)
			}
		})
	}
}

// fakeSMTP is a minimal SMTP server whose RCPT reply is chosen per connection.
type fakeSMTP struct {
	addr      string
	conns     atomic.Int32
	mu        sync.Mutex
	delivered []string
}

func newFakeSMTP(t *testing.T, rcpt func(conn int) string) *fakeSMTP {
	t.Helper()
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	f := &fakeSMTP{addr: lis.Addr().String()}
	t.Cleanup(func() { _ = lis.Close() })
	go func() {
		for {
			c, err := lis.Accept()
			if err != nil {
				return
			}
			go f.serve(c, int(f.conns.Add(1)), rcpt)
		}
	}()
	return f
}

func (f *fakeSMTP) serve(c net.Conn, n int, rcpt func(int) string) {
	defer c.Close()
	r := bufio.NewReader(c)
	say := func(s string) { _, _ = c.Write([]byte(s + "\r\n")) }
	say("220 fake")
	var data strings.Builder
	for {
		line, err := r.ReadString('\n')
		if err != nil {
			return
		}
		switch cmd := strings.ToUpper(strings.TrimSpace(line)); {
		case strings.HasPrefix(cmd, "EHLO"), strings.HasPrefix(cmd, "HELO"):
			say("250 fake")
		case strings.HasPrefix(cmd, "MAIL"):
			say("250 ok")
		case strings.HasPrefix(cmd, "RCPT"):
			say(rcpt(n))
		case cmd == "DATA":
			say("354 go")
			for {
				l, err := r.ReadString('\n')
				if err != nil {
					return
				}
				if strings.TrimRight(l, "\r\n") == "." {
					break
				}
				data.WriteString(l)
			}
			f.mu.Lock()
			f.delivered = append(f.delivered, data.String())
			f.mu.Unlock()
			say("250 queued")
		case cmd == "QUIT":
			say("221 bye")
			return
		default:
			say("500 what")
		}
	}
}

func (f *fakeSMTP) settings(t *testing.T) *SMTPSettings {
	host, ps, _ := net.SplitHostPort(f.addr)
	port, _ := strconv.Atoi(ps)
	return NewSMTPSettings(SMTPConfig{Host: host, Port: port, From: "sqlaudit@x.com", TLS: "none"})
}

func TestDeliverEmailRetryPolicy(t *testing.T) {
	ch := store.NotificationChannel{ID: "c", Name: "dbas", Type: store.ChannelEmail, Recipients: []string{"a@x.com", "b@x.com"}}
	t.Run("delivers once", func(t *testing.T) {
		f := newFakeSMTP(t, func(int) string { return "250 ok" })
		res, err := testDeliverer(f.settings(t)).Deliver(context.Background(), ch, testNotification)
		if err != nil || res.Status != "sent" || res.Category != "ok" || res.Attempts != 1 || len(f.delivered) != 1 {
			t.Fatalf("result = %+v err=%v delivered=%d", res, err, len(f.delivered))
		}
		if !strings.Contains(f.delivered[0], "Subject: [SQL Audit] Test notification") || !strings.Contains(f.delivered[0], "To: a@x.com, b@x.com") {
			t.Fatalf("message = %q", f.delivered[0])
		}
		for _, want := range []string{"Content-Type: multipart/alternative", "Content-Type: text/plain; charset=utf-8", "Content-Type: text/html; charset=utf-8"} {
			if !strings.Contains(f.delivered[0], want) {
				t.Fatalf("message lacks %q: %q", want, f.delivered[0])
			}
		}
	})
	t.Run("temporary 4xx retried until ok", func(t *testing.T) {
		f := newFakeSMTP(t, func(n int) string {
			if n < 3 {
				return "451 try later"
			}
			return "250 ok"
		})
		res, err := testDeliverer(f.settings(t)).Deliver(context.Background(), ch, testNotification)
		if err != nil || res.Status != "sent" || res.Attempts != 3 || f.conns.Load() != 3 {
			t.Fatalf("result = %+v err=%v conns=%d", res, err, f.conns.Load())
		}
	})
	t.Run("persistent 4xx stops at 3", func(t *testing.T) {
		f := newFakeSMTP(t, func(int) string { return "450 mailbox busy" })
		res, err := testDeliverer(f.settings(t)).Deliver(context.Background(), ch, testNotification)
		if err == nil || res.Status != "failed" || res.Category != "smtp_temporary" || res.Attempts != 3 || f.conns.Load() != 3 {
			t.Fatalf("result = %+v err=%v conns=%d", res, err, f.conns.Load())
		}
	})
	t.Run("permanent 5xx fails fast", func(t *testing.T) {
		f := newFakeSMTP(t, func(int) string { return "550 no such user" })
		res, err := testDeliverer(f.settings(t)).Deliver(context.Background(), ch, testNotification)
		if err == nil || res.Status != "failed" || res.Category != "smtp_rejected" || res.Attempts != 1 || f.conns.Load() != 1 {
			t.Fatalf("result = %+v err=%v conns=%d", res, err, f.conns.Load())
		}
		if strings.Contains(res.Message, "no such user") {
			t.Fatalf("server text must not reach the result: %q", res.Message)
		}
	})
	t.Run("connection refused is transient", func(t *testing.T) {
		lis, _ := net.Listen("tcp", "127.0.0.1:0")
		host, ps, _ := net.SplitHostPort(lis.Addr().String())
		_ = lis.Close()
		port, _ := strconv.Atoi(ps)
		cfg := NewSMTPSettings(SMTPConfig{Host: host, Port: port, From: "f@x.com", TLS: "none"})
		res, err := testDeliverer(cfg).Deliver(context.Background(), ch, testNotification)
		if err == nil || res.Category != "smtp_connection" || res.Attempts != 3 {
			t.Fatalf("result = %+v err=%v", res, err)
		}
	})
}
