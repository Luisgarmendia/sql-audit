package rules

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

var now = time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)

type fixture struct {
	t   *testing.T
	s   *store.Store
	seq uint64
}

func newFixture(t *testing.T) *fixture {
	t.Helper()
	s, err := store.Open(filepath.Join(t.TempDir(), "rules.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return &fixture{t: t, s: s}
}

func (f *fixture) event(principal, instance, action string, at time.Time) {
	f.t.Helper()
	f.seq++
	err := f.s.Insert(context.Background(), store.Event{
		ID: "e" + time.Duration(f.seq).String(), OccurredAt: at, ReceivedAt: at, InstanceID: instance,
		Engine: "sqlserver", Category: "login", Action: action, Principal: principal,
		Severity: "info", SessionID: "s", SequenceNo: f.seq, Raw: "{}",
	})
	if err != nil {
		f.t.Fatal(err)
	}
}

func (f *fixture) failures(principal, instance string, n int, end time.Time) {
	for i := 0; i < n; i++ {
		f.event(principal, instance, "LOGIN_FAILED", end.Add(-time.Duration(i)*time.Second))
	}
}

func (f *fixture) rule(channel, target string, enabled bool) store.AlarmRule {
	f.t.Helper()
	return f.ruleWithSilence(channel, target, 0, enabled)
}

func (f *fixture) ruleWithSilence(channel, target string, silenceMinutes int, enabled bool) store.AlarmRule {
	f.t.Helper()
	r, err := f.s.CreateRule(context.Background(), store.AlarmRule{
		Name: "failed logins", Filter: store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal", "instance_id"}, Threshold: 5, WindowSeconds: 600,
		SilenceMinutes: silenceMinutes, NotifyChannel: channel, NotifyTarget: target, Enabled: enabled,
	}, now)
	if err != nil {
		f.t.Fatal(err)
	}
	return r
}

type recorder struct {
	mu sync.Mutex
	ns []Notification
}

func (r *recorder) Notify(_ context.Context, n Notification) error {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.ns = append(r.ns, n)
	return nil
}

func (r *recorder) count() int {
	r.mu.Lock()
	defer r.mu.Unlock()
	return len(r.ns)
}

func engine(f *fixture, rec Notifier) *Engine {
	return NewEngine(f.s, map[string]Notifier{"log": rec})
}

func TestThreshold(t *testing.T) {
	ctx := context.Background()
	for _, tc := range []struct {
		name string
		n    int
		want int
	}{{"four does not fire", 4, 0}, {"five fires", 5, 1}} {
		t.Run(tc.name, func(t *testing.T) {
			f := newFixture(t)
			f.rule("log", "", true)
			f.failures("alice", "i1", tc.n, now.Add(-time.Second))
			rec := &recorder{}
			if err := engine(f, rec).Evaluate(ctx, now); err != nil {
				t.Fatal(err)
			}
			inc, _ := f.s.ListIncidents(ctx, "")
			if len(inc) != tc.want || rec.count() != tc.want {
				t.Fatalf("incidents = %d notifications = %d, want %d", len(inc), rec.count(), tc.want)
			}
			if tc.want == 1 && (inc[0].EventCount != 5 || inc[0].Status != store.IncidentOpen) {
				t.Fatalf("unexpected %+v", inc[0])
			}
		})
	}
}

func TestWindowBoundsAndFilter(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", true)
	// 3 inside, 2 older than the window, 5 other action: never 5 matching in window.
	f.failures("alice", "i1", 3, now.Add(-time.Second))
	f.event("alice", "i1", "LOGIN_FAILED", now.Add(-11*time.Minute))
	f.event("alice", "i1", "LOGIN_FAILED", now.Add(-12*time.Minute))
	f.event("alice", "i1", "LOGIN_FAILED", now) // upper bound is exclusive
	for i := 0; i < 5; i++ {
		f.event("alice", "i1", "LOGIN_OK", now.Add(-time.Duration(i+1)*time.Second))
	}
	if err := engine(f, &recorder{}).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 0 {
		t.Fatalf("incidents = %+v", inc)
	}
}

func TestNewFilterKeysEvaluate(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	var filter store.AlarmFilter
	if err := json.Unmarshal([]byte(`{"principal":{"contains":"ali"}}`), &filter); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.CreateRule(ctx, store.AlarmRule{
		Name: "new filter", Filter: filter, GroupBy: []string{"principal"}, Threshold: 5,
		WindowSeconds: 600, NotifyChannel: "log", Enabled: true,
	}, now); err != nil {
		t.Fatal(err)
	}
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	f.failures("bob", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	if err := engine(f, rec).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	inc, _ := f.s.ListIncidents(ctx, "")
	if len(inc) != 1 || rec.count() != 1 {
		t.Fatalf("incidents = %+v notifications = %d, want only alice", inc, rec.count())
	}
	var key map[string]string
	if err := json.Unmarshal([]byte(inc[0].GroupKey), &key); err != nil || key["principal"] != "alice" {
		t.Fatalf("group key = %s (%v)", inc[0].GroupKey, err)
	}
}

func TestFilterConditionArrayEvaluate(t *testing.T) {
	ctx := context.Background()
	cases := []struct {
		name, filter string
		want         string // principal of the only incident, "" for none
	}{
		{"array AND", `{"action":[{"contains":"LOGIN"},{"not_contains":"OK"}]}`, "alice"},
		{"negation over absent field never matches", `{"client_host":{"not_contains":"host"}}`, ""},
		{"ne over absent field never matches", `{"client_host":{"ne":"HostA"}}`, ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := newFixture(t)
			var filter store.AlarmFilter
			if err := json.Unmarshal([]byte(tc.filter), &filter); err != nil {
				t.Fatal(err)
			}
			if _, err := f.s.CreateRule(ctx, store.AlarmRule{
				Name: "conds", Filter: filter, GroupBy: []string{"principal"}, Threshold: 5,
				WindowSeconds: 600, NotifyChannel: "log", Enabled: true,
			}, now); err != nil {
				t.Fatal(err)
			}
			f.failures("alice", "i1", 5, now.Add(-time.Second))
			for i := 0; i < 5; i++ {
				f.event("bob", "i1", "LOGIN_OK", now.Add(-time.Duration(i+1)*time.Second))
			}
			if err := engine(f, &recorder{}).Evaluate(ctx, now); err != nil {
				t.Fatal(err)
			}
			inc, _ := f.s.ListIncidents(ctx, "")
			if tc.want == "" {
				if len(inc) != 0 {
					t.Fatalf("incidents = %+v, want none", inc)
				}
				return
			}
			if len(inc) != 1 {
				t.Fatalf("incidents = %+v, want one", inc)
			}
			var key map[string]string
			if err := json.Unmarshal([]byte(inc[0].GroupKey), &key); err != nil || key["principal"] != tc.want {
				t.Fatalf("group key = %s (%v), want principal %s", inc[0].GroupKey, err, tc.want)
			}
		})
	}
}

func TestGroupsDoNotMerge(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", true)
	f.failures("alice", "i1", 3, now.Add(-time.Second))
	f.failures("bob", "i1", 3, now.Add(-time.Second))
	f.failures("alice", "i2", 3, now.Add(-time.Second))
	f.failures("carol", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	if err := engine(f, rec).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	inc, _ := f.s.ListIncidents(ctx, "")
	if len(inc) != 1 || rec.count() != 1 {
		t.Fatalf("incidents = %+v", inc)
	}
	var key map[string]string
	if err := json.Unmarshal([]byte(inc[0].GroupKey), &key); err != nil || key["principal"] != "carol" || key["instance_id"] != "i1" {
		t.Fatalf("group key = %s (%v)", inc[0].GroupKey, err)
	}
}

func TestReevaluationUpdatesInsteadOfDuplicating(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	e := engine(f, rec)
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	later := now.Add(time.Minute)
	f.failures("alice", "i1", 2, later.Add(-time.Second))
	if err := e.Evaluate(ctx, later); err != nil {
		t.Fatal(err)
	}
	inc, _ := f.s.ListIncidents(ctx, "")
	if len(inc) != 1 || inc[0].EventCount != 7 || rec.count() != 1 {
		t.Fatalf("incidents = %+v notifications = %d", inc, rec.count())
	}
	if !inc[0].LastEventAt.Equal(later.Add(-time.Second)) {
		t.Fatalf("last_event_at = %v", inc[0].LastEventAt)
	}
}

func TestAutoResolveAfterQuietWindow(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", true)
	last := now.Add(-time.Second)
	f.failures("alice", "i1", 5, last)
	rec := &recorder{}
	e := engine(f, rec)
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	// Window still contains the burst: stays open.
	if err := e.Evaluate(ctx, now.Add(5*time.Minute)); err != nil {
		t.Fatal(err)
	}
	if inc, _ := f.s.ListIncidents(ctx, "", store.IncidentOpen); len(inc) != 1 {
		t.Fatalf("expected still open, got %+v", inc)
	}
	// Quiet for a full window after the last event: resolves.
	resolveAt := last.Add(10*time.Minute + time.Second)
	if err := e.Evaluate(ctx, resolveAt); err != nil {
		t.Fatal(err)
	}
	inc, _ := f.s.ListIncidents(ctx, "")
	if len(inc) != 1 || inc[0].Status != store.IncidentResolved || inc[0].ClosedAt == nil || !inc[0].ClosedAt.Equal(resolveAt) {
		t.Fatalf("unexpected %+v", inc)
	}
	// A new burst opens a fresh incident and notifies again.
	f.failures("alice", "i1", 5, resolveAt.Add(time.Minute))
	if err := e.Evaluate(ctx, resolveAt.Add(2*time.Minute)); err != nil {
		t.Fatal(err)
	}
	if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 2 || rec.count() != 2 {
		t.Fatalf("incidents = %d notifications = %d", len(inc), rec.count())
	}
}

func TestDisabledRuleNeverFires(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", false)
	f.failures("alice", "i1", 9, now.Add(-time.Second))
	rec := &recorder{}
	if err := engine(f, rec).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 0 || rec.count() != 0 {
		t.Fatalf("incidents = %+v", inc)
	}
}

func TestWebhookNotifier(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	var calls atomic.Int32
	var body map[string]any
	var mu sync.Mutex
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		mu.Lock()
		defer mu.Unlock()
		if r.Method != http.MethodPost || r.Header.Get("Content-Type") != "application/json" {
			t.Errorf("method %s content-type %s", r.Method, r.Header.Get("Content-Type"))
		}
		_ = json.NewDecoder(r.Body).Decode(&body)
	}))
	defer srv.Close()
	f.rule("webhook", srv.URL, true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	e := NewEngine(f.s, DefaultNotifiers())
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	f.failures("alice", "i1", 1, now.Add(30*time.Second))
	if err := e.Evaluate(ctx, now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	if calls.Load() != 1 {
		t.Fatalf("webhook calls = %d, want 1", calls.Load())
	}
	mu.Lock()
	defer mu.Unlock()
	if body["rule"] != "failed logins" || body["event_count"] != float64(5) || body["opened_at"] != now.Format(time.RFC3339) ||
		body["group_key"] == "" {
		t.Fatalf("payload = %v", body)
	}
}

func TestFailingWebhookDoesNotBreakEvaluation(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusInternalServerError)
	}))
	defer srv.Close()
	f.rule("webhook", srv.URL, true)
	f.rule("unknown-channel", "", true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	if err := NewEngine(f.s, DefaultNotifiers()).Evaluate(ctx, now); err != nil {
		t.Fatalf("evaluate: %v", err)
	}
	if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 2 {
		t.Fatalf("incidents = %d, want 2", len(inc))
	}
}

func TestWebhookNotifierErrors(t *testing.T) {
	w := NewWebhookNotifier()
	if err := w.Notify(context.Background(), Notification{Rule: store.AlarmRule{NotifyTarget: "ftp://x"}}); err == nil {
		t.Fatal("expected scheme error")
	}
	if w.Client.Timeout != 5*time.Second {
		t.Fatalf("timeout = %v", w.Client.Timeout)
	}
}

func TestRunEvaluatesUntilCancelled(t *testing.T) {
	f := newFixture(t)
	f.rule("log", "", true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	e := engine(f, rec)
	e.Clock = func() time.Time { return now }
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan error, 1)
	go func() { done <- e.Run(ctx, 5*time.Millisecond) }()
	deadline := time.Now().Add(5 * time.Second)
	for rec.count() == 0 && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
	cancel()
	if err := <-done; !errors.Is(err, context.Canceled) {
		t.Fatalf("run err = %v", err)
	}
	if rec.count() != 1 {
		t.Fatalf("notifications = %d", rec.count())
	}
}

func captureLogs() (*slog.Logger, *bytes.Buffer) {
	var buf bytes.Buffer
	return slog.New(slog.NewTextHandler(&buf, nil)), &buf
}

func TestSilenceSuppressesNotificationWithinWindow(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	f.ruleWithSilence("webhook", srv.URL, 20, true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	log, logBuf := captureLogs()
	e := NewEngine(f.s, DefaultNotifiers())
	e.Logger = log
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if hits.Load() != 1 {
		t.Fatalf("first open hits = %d, want 1", hits.Load())
	}

	resolveAt := now.Add(11 * time.Minute)
	if err := e.Evaluate(ctx, resolveAt); err != nil {
		t.Fatal(err)
	}
	f.failures("alice", "i1", 5, resolveAt.Add(time.Minute))
	if err := e.Evaluate(ctx, resolveAt.Add(2*time.Minute)); err != nil {
		t.Fatal(err)
	}
	if hits.Load() != 1 {
		t.Fatalf("second open within silence hits = %d, want 1", hits.Load())
	}
	incs, err := f.s.ListIncidents(ctx, "")
	if err != nil {
		t.Fatal(err)
	}
	if len(incs) != 2 {
		t.Fatalf("incidents = %+v, want 2", incs)
	}
	var openNotified, resolvedNotified bool
	for _, inc := range incs {
		if inc.Status == store.IncidentOpen {
			openNotified = inc.NotifiedAt != nil
		}
		if inc.Status == store.IncidentResolved && inc.NotifiedAt != nil && inc.NotifiedAt.Equal(now) {
			resolvedNotified = true
		}
	}
	if openNotified || !resolvedNotified {
		t.Fatalf("notified_at open=%v resolved=%v incidents=%+v", openNotified, resolvedNotified, incs)
	}
	logs := logBuf.String()
	if !strings.Contains(logs, "notification suppressed for failed logins/") || !strings.Contains(logs, "(silence 20 min)") {
		t.Fatalf("suppression log missing: %s", logs)
	}
}

func TestSilenceZeroNotifiesEveryOpen(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	f.ruleWithSilence("webhook", srv.URL, 0, true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	e := NewEngine(f.s, DefaultNotifiers())
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	resolveAt := now.Add(11 * time.Minute)
	if err := e.Evaluate(ctx, resolveAt); err != nil {
		t.Fatal(err)
	}
	f.failures("alice", "i1", 5, resolveAt.Add(time.Minute))
	if err := e.Evaluate(ctx, resolveAt.Add(2*time.Minute)); err != nil {
		t.Fatal(err)
	}
	if hits.Load() != 2 {
		t.Fatalf("notifications with silence 0 = %d, want 2", hits.Load())
	}
	incs, _ := f.s.ListIncidents(ctx, "")
	if len(incs) != 2 {
		t.Fatalf("incidents = %d, want 2", len(incs))
	}
	for _, inc := range incs {
		if inc.NotifiedAt == nil {
			t.Fatalf("incident missing notified_at: %+v", inc)
		}
	}
}

func TestWebhookRetriesThenSucceeds(t *testing.T) {
	ctx := context.Background()
	var calls, delivered atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		n := calls.Add(1)
		if n <= 2 {
			w.WriteHeader(http.StatusInternalServerError)
			return
		}
		delivered.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	w := NewWebhookNotifier()
	err := w.Notify(ctx, Notification{
		Rule: store.AlarmRule{Name: "r", NotifyTarget: srv.URL}, GroupKey: "{}", EventCount: 1, OpenedAt: now,
	})
	if err != nil {
		t.Fatalf("notify: %v", err)
	}
	if calls.Load() != 3 || delivered.Load() != 1 {
		t.Fatalf("calls = %d delivered = %d, want 3 and 1", calls.Load(), delivered.Load())
	}
}

func TestWebhookRetriesExhaustedLogsAndContinues(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	var calls atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		calls.Add(1)
		w.WriteHeader(http.StatusInternalServerError)
	}))
	defer srv.Close()
	f.rule("webhook", srv.URL, true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	log, logBuf := captureLogs()
	e := NewEngine(f.s, DefaultNotifiers())
	e.Logger = log
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatalf("evaluate: %v", err)
	}
	if calls.Load() != 3 {
		t.Fatalf("attempts = %d, want 3", calls.Load())
	}
	if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 1 || inc[0].NotifiedAt != nil {
		t.Fatalf("incidents = %+v", inc)
	}
	logs := logBuf.String()
	if strings.Count(logs, "notify failed") != 1 || !strings.Contains(logs, "status 500") {
		t.Fatalf("failure log = %s", logs)
	}
}

func TestSlackPayload(t *testing.T) {
	ctx := context.Background()
	var calls atomic.Int32
	var mu sync.Mutex
	var rawBody map[string]any
	var contentType string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		mu.Lock()
		defer mu.Unlock()
		contentType = r.Header.Get("Content-Type")
		_ = json.NewDecoder(r.Body).Decode(&rawBody)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	f := newFixture(t)
	f.rule("slack", srv.URL, true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	if err := NewEngine(f.s, DefaultNotifiers()).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if calls.Load() != 1 {
		t.Fatalf("slack calls = %d, want 1", calls.Load())
	}
	mu.Lock()
	defer mu.Unlock()
	if contentType != "application/json" || len(rawBody) != 1 {
		t.Fatalf("content-type = %q payload = %v", contentType, rawBody)
	}
	text, ok := rawBody["text"].(string)
	if !ok || text == "" || strings.ContainsAny(text, "\r\n") || !strings.Contains(text, "failed logins") ||
		!strings.Contains(text, "5 events") {
		t.Fatalf("slack text = %q", text)
	}
}

type fakeSMTPCapture struct {
	mu    sync.Mutex
	from  string
	rcpts []string
	data  string
}

func (c *fakeSMTPCapture) snapshot() (string, []string, string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.from, append([]string(nil), c.rcpts...), c.data
}

func startFakeSMTP(t *testing.T) (string, int, *fakeSMTPCapture, <-chan struct{}) {
	t.Helper()
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = lis.Close() })
	cap := &fakeSMTPCapture{}
	done := make(chan struct{})
	go func() {
		defer close(done)
		conn, err := lis.Accept()
		if err != nil {
			return
		}
		defer conn.Close()
		r := bufio.NewReader(conn)
		w := bufio.NewWriter(conn)
		write := func(line string) {
			_, _ = fmt.Fprintf(w, "%s\r\n", line)
			_ = w.Flush()
		}
		write("220 fake ESMTP ready")
		inData := false
		var data strings.Builder
		for {
			line, err := r.ReadString('\n')
			if err != nil {
				return
			}
			trimmed := strings.TrimRight(line, "\r\n")
			if inData {
				if trimmed == "." {
					inData = false
					cap.mu.Lock()
					cap.data = data.String()
					cap.mu.Unlock()
					write("250 OK queued")
					continue
				}
				data.WriteString(trimmed)
				data.WriteString("\n")
				continue
			}
			upper := strings.ToUpper(trimmed)
			switch {
			case strings.HasPrefix(upper, "EHLO"), strings.HasPrefix(upper, "HELO"):
				write("250 fake")
			case strings.HasPrefix(upper, "MAIL FROM:"):
				cap.mu.Lock()
				cap.from = trimmed[len("MAIL FROM:"):]
				cap.mu.Unlock()
				write("250 OK")
			case strings.HasPrefix(upper, "RCPT TO:"):
				cap.mu.Lock()
				cap.rcpts = append(cap.rcpts, trimmed[len("RCPT TO:"):])
				cap.mu.Unlock()
				write("250 OK")
			case upper == "DATA":
				inData = true
				data.Reset()
				write("354 go ahead")
			case strings.HasPrefix(upper, "QUIT"):
				write("221 Bye")
				return
			default:
				write("250 OK")
			}
		}
	}()
	host, portStr, err := net.SplitHostPort(lis.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	port, err := strconv.Atoi(portStr)
	if err != nil {
		t.Fatal(err)
	}
	return host, port, cap, done
}

func TestEmailNotifierFakeSMTP(t *testing.T) {
	ctx := context.Background()
	host, port, cap, done := startFakeSMTP(t)
	n := Notification{
		Rule: store.AlarmRule{
			Name:          "failed logins",
			NotifyChannel: "email",
			NotifyTarget:  "ops@example.com, oncall@example.com",
		},
		GroupKey:   `{"principal":"alice"}`,
		EventCount: 5,
		OpenedAt:   now,
	}
	en := &EmailNotifier{SMTP: SMTPConfig{
		Host: host, Port: port, From: "alerts@example.com", TLS: "none",
	}}
	if err := en.Notify(ctx, n); err != nil {
		t.Fatalf("notify: %v", err)
	}
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("fake SMTP did not finish")
	}
	from, rcpts, data := cap.snapshot()
	if !strings.Contains(from, "<alerts@example.com>") {
		t.Fatalf("MAIL FROM = %q", from)
	}
	if len(rcpts) != 2 || !strings.Contains(rcpts[0], "<ops@example.com>") ||
		!strings.Contains(rcpts[1], "<oncall@example.com>") {
		t.Fatalf("RCPT TO = %v", rcpts)
	}
	for _, want := range []string{
		"From: alerts@example.com",
		"To: ops@example.com, oncall@example.com",
		`Subject: [SQL Audit] failed logins: {"principal":"alice"} (5 events)`,
		"Rule: failed logins",
		`Group: {"principal":"alice"}`,
		"Events: 5",
		"Opened at: " + now.Format(time.RFC3339),
	} {
		if !strings.Contains(data, want) {
			t.Errorf("email message missing %q:\n%s", want, data)
		}
	}
}

func TestEmailNotifierErrors(t *testing.T) {
	ctx := context.Background()
	n := Notification{Rule: store.AlarmRule{Name: "r", NotifyTarget: "ops@example.com"}, GroupKey: "{}", OpenedAt: now}
	if err := (&EmailNotifier{}).Notify(ctx, n); err == nil || !strings.Contains(err.Error(), "smtp host") {
		t.Fatalf("missing host err = %v", err)
	}
	bad := n
	bad.Rule.NotifyTarget = "not-an-email"
	if err := (&EmailNotifier{SMTP: SMTPConfig{Host: "127.0.0.1", Port: 1, From: "a@b", TLS: "none"}}).Notify(ctx, bad); err == nil {
		t.Fatal("expected invalid target error")
	}
}

func TestEmailMissingSMTPLogsAndPasswordNeverLogged(t *testing.T) {
	ctx := context.Background()
	t.Run("missing smtp logs error and continues", func(t *testing.T) {
		f := newFixture(t)
		f.rule("email", "ops@example.com", true)
		f.failures("alice", "i1", 5, now.Add(-time.Second))
		log, logBuf := captureLogs()
		e := NewEngine(f.s, DefaultNotifiers(SMTPConfig{}))
		e.Logger = log
		if err := e.Evaluate(ctx, now); err != nil {
			t.Fatalf("evaluate: %v", err)
		}
		if inc, _ := f.s.ListIncidents(ctx, ""); len(inc) != 1 || inc[0].NotifiedAt != nil {
			t.Fatalf("incidents = %+v", inc)
		}
		if logs := logBuf.String(); !strings.Contains(logs, "notify failed") || !strings.Contains(logs, "smtp host") {
			t.Fatalf("log = %s", logs)
		}
	})

	t.Run("smtp password is never logged", func(t *testing.T) {
		ln, err := net.Listen("tcp", "127.0.0.1:0")
		if err != nil {
			t.Fatal(err)
		}
		host, portStr, _ := net.SplitHostPort(ln.Addr().String())
		_ = ln.Close()
		port, _ := strconv.Atoi(portStr)
		const password = "super-secret-smtp-password"
		f := newFixture(t)
		f.rule("email", "ops@example.com", true)
		f.failures("alice", "i1", 5, now.Add(-time.Second))
		log, logBuf := captureLogs()
		e := NewEngine(f.s, DefaultNotifiers(SMTPConfig{
			Host: host, Port: port, User: "alerts@example.com", Password: password,
			From: "alerts@example.com", TLS: "none",
		}))
		e.Logger = log
		if err := e.Evaluate(ctx, now); err != nil {
			t.Fatalf("evaluate: %v", err)
		}
		logs := logBuf.String()
		if strings.Contains(logs, password) {
			t.Fatalf("password leaked in logs: %s", logs)
		}
		if !strings.Contains(logs, "notify failed") {
			t.Fatalf("expected failure log, got: %s", logs)
		}
	})
}

func TestDefaultNotifiersChannels(t *testing.T) {
	ns := DefaultNotifiers()
	for _, ch := range []string{"log", "webhook", "email", "slack"} {
		if _, ok := ns[ch]; !ok {
			t.Errorf("missing notifier for %q", ch)
		}
	}
}

func TestAutoResolveRecordsSystemActor(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", true)
	last := now.Add(-time.Second)
	f.failures("alice", "i1", 5, last)
	e := engine(f, &recorder{})
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	resolveAt := last.Add(10*time.Minute + time.Second)
	if err := e.Evaluate(ctx, resolveAt); err != nil {
		t.Fatal(err)
	}
	inc, _ := f.s.ListIncidents(ctx, "")
	if len(inc) != 1 || inc[0].ResolvedBy == nil || *inc[0].ResolvedBy != "sistema" ||
		inc[0].ResolvedAt == nil || !inc[0].ResolvedAt.Equal(resolveAt) || inc[0].AcknowledgedBy != nil {
		t.Fatalf("auto-resolved incident = %+v", inc)
	}
}
