package rules

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"path/filepath"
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
	r, err := f.s.CreateRule(context.Background(), store.AlarmRule{
		Name: "failed logins", Filter: store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal", "instance_id"}, Threshold: 5, WindowSeconds: 600,
		NotifyChannel: channel, NotifyTarget: target, Enabled: enabled,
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
