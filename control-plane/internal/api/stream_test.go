package api_test

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

func newStreamHub(t *testing.T, opts ...stream.Option) *stream.Hub {
	t.Helper()
	h := stream.NewHub(opts...)
	t.Cleanup(h.Close)
	return h
}

func newStreamHandler(t *testing.T, hub *stream.Hub, opts ...api.Option) (http.Handler, *store.Store) {
	t.Helper()
	st := mustStore(t)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	all := append([]api.Option{api.WithEventHub(hub)}, opts...)
	return api.NewHandler(st, log, testAdminToken, all...), st
}

type sseFrame struct {
	retry    string
	id       string
	event    string
	data     string
	comments []string
}

func (f sseFrame) hasPing() bool {
	for _, c := range f.comments {
		if strings.TrimSpace(c) == ": ping" {
			return true
		}
	}
	return false
}

type sseClient struct {
	cancel context.CancelFunc
	body   io.ReadCloser
	frames chan sseFrame
	errs   chan error
}

func startSSEClient(t *testing.T, srv *httptest.Server, target, token string, headers map[string]string) (*sseClient, *http.Response) {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, srv.URL+target, nil)
	if err != nil {
		cancel()
		t.Fatal(err)
	}
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	for k, v := range headers {
		req.Header.Set(k, v)
	}
	resp, err := srv.Client().Do(req)
	if err != nil {
		cancel()
		t.Fatalf("open stream: %v", err)
	}
	c := &sseClient{cancel: cancel, body: resp.Body, frames: make(chan sseFrame, 16), errs: make(chan error, 1)}
	go c.readLoop()
	t.Cleanup(c.close)
	return c, resp
}

func openStream(t *testing.T, h http.Handler, target, token string, headers map[string]string) (*sseClient, *http.Response) {
	t.Helper()
	srv := httptest.NewServer(h)
	t.Cleanup(srv.Close)
	return startSSEClient(t, srv, target, token, headers)
}

func (c *sseClient) close() {
	c.cancel()
	_ = c.body.Close()
}

func (c *sseClient) readLoop() {
	r := bufio.NewReader(c.body)
	var cur sseFrame
	hasLine := false
	emit := func() {
		if !hasLine {
			return
		}
		c.frames <- cur
		cur = sseFrame{}
		hasLine = false
	}
	for {
		line, err := r.ReadString('\n')
		if len(line) > 0 {
			line = strings.TrimRight(line, "\r\n")
			if line == "" {
				emit()
			} else {
				hasLine = true
				if strings.HasPrefix(line, ":") {
					cur.comments = append(cur.comments, line)
				} else if field, value, ok := strings.Cut(line, ":"); ok {
					value = strings.TrimPrefix(value, " ")
					switch field {
					case "retry":
						cur.retry = value
					case "id":
						cur.id = value
					case "event":
						cur.event = value
					case "data":
						cur.data = value
					}
				}
			}
		}
		if err != nil {
			emit()
			if !errors.Is(err, io.EOF) && !errors.Is(err, context.Canceled) {
				select {
				case c.errs <- err:
				default:
				}
			}
			return
		}
	}
}

func (c *sseClient) nextFrame(t *testing.T, timeout time.Duration) sseFrame {
	t.Helper()
	select {
	case f := <-c.frames:
		return f
	case err := <-c.errs:
		t.Fatalf("read stream: %v", err)
	case <-time.After(timeout):
		t.Fatal("timed out waiting for SSE frame")
		return sseFrame{}
	}
	return sseFrame{}
}

func (c *sseClient) nextDataFrame(t *testing.T, timeout time.Duration) sseFrame {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for {
		left := time.Until(deadline)
		if left <= 0 {
			t.Fatal("timed out waiting for SSE data frame")
		}
		f := c.nextFrame(t, left)
		if f.event != "" || f.data != "" {
			return f
		}
	}
}

type streamEnvelope struct {
	ID   uint64         `json:"id"`
	Type string         `json:"type"`
	TS   string         `json:"ts"`
	Data map[string]any `json:"data"`
}

func decodeEnvelope(t *testing.T, frame sseFrame) streamEnvelope {
	t.Helper()
	var env streamEnvelope
	if err := json.Unmarshal([]byte(frame.data), &env); err != nil {
		t.Fatalf("decode envelope %q: %v", frame.data, err)
	}
	return env
}

func waitStreamFor(t *testing.T, what string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(2 * time.Second)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
		time.Sleep(2 * time.Millisecond)
	}
}

func TestStreamRequiresAuthAndAllowsViewer(t *testing.T) {
	hub := newStreamHub(t)
	h, st := newStreamHandler(t, hub)

	req := httptest.NewRequest(http.MethodGet, "/api/stream", nil)
	req.Host = "127.0.0.1:8080"
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusUnauthorized {
		t.Fatalf("unauthenticated status = %d, want 401; body %s", rec.Code, rec.Body)
	}
	if got := rec.Header().Get("WWW-Authenticate"); got != "Bearer" {
		t.Fatalf("WWW-Authenticate = %q", got)
	}
	if strings.TrimSpace(rec.Body.String()) != `{"error":"unauthorized"}` {
		t.Fatalf("unauthorized body = %s", rec.Body)
	}

	viewer := viewerToken(t, st)
	client, resp := openStream(t, h, "/api/stream", viewer, nil)
	defer client.close()
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("viewer stream status = %d, want 200", resp.StatusCode)
	}
	ready := client.nextDataFrame(t, time.Second)
	if ready.event != "ready" {
		t.Fatalf("first event = %q, want ready", ready.event)
	}
}

func TestStreamHeadersReadyAndEventFrames(t *testing.T) {
	fixed := time.Date(2026, 6, 1, 10, 20, 30, 0, time.UTC)
	hub := newStreamHub(t, stream.WithClock(func() time.Time { return fixed }))
	h, _ := newStreamHandler(t, hub)
	client, resp := openStream(t, h, "/api/stream", testAdminToken, nil)
	defer client.close()
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("status = %d, want 200", resp.StatusCode)
	}
	headers := map[string]string{
		"Content-Type":      "text/event-stream; charset=utf-8",
		"Cache-Control":     "no-cache, no-transform",
		"Connection":        "keep-alive",
		"X-Accel-Buffering": "no",
	}
	for name, want := range headers {
		if got := resp.Header.Get(name); got != want {
			t.Errorf("%s = %q, want %q", name, got, want)
		}
	}
	ready := client.nextDataFrame(t, time.Second)
	if ready.retry != "3000" || ready.event != "ready" {
		t.Fatalf("ready frame = %+v", ready)
	}
	var readyData struct {
		ID uint64 `json:"id"`
		TS string `json:"ts"`
	}
	if err := json.Unmarshal([]byte(ready.data), &readyData); err != nil {
		t.Fatalf("ready data %q: %v", ready.data, err)
	}
	if readyData.ID != 0 || readyData.TS != fixed.Format(time.RFC3339) {
		t.Fatalf("ready data = %+v", readyData)
	}

	hub.Publish("incident.opened", map[string]any{
		"incident_id": "inc1", "rule_id": "r1", "rule_name": "Failed logins", "status": "open", "event_count": 5,
	})
	hub.Publish("settings.changed", map[string]any{"scope": "timezone"})

	first := client.nextDataFrame(t, time.Second)
	if first.id != "1" || first.event != "incident.opened" {
		t.Fatalf("first frame = %+v", first)
	}
	env := decodeEnvelope(t, first)
	if env.ID != 1 || env.Type != "incident.opened" || env.TS != fixed.Format(time.RFC3339) {
		t.Fatalf("first envelope = %+v", env)
	}
	if env.Data["incident_id"] != "inc1" || env.Data["rule_id"] != "r1" || env.Data["rule_name"] != "Failed logins" ||
		env.Data["status"] != "open" || env.Data["event_count"] != float64(5) {
		t.Fatalf("first data = %#v", env.Data)
	}
	second := client.nextDataFrame(t, time.Second)
	env2 := decodeEnvelope(t, second)
	if second.id != "2" || second.event != "settings.changed" || env2.ID != 2 || env2.Data["scope"] != "timezone" {
		t.Fatalf("second frame = %+v data=%#v", second, env2)
	}
}

func TestStreamTopicFilter(t *testing.T) {
	hub := newStreamHub(t)
	h, _ := newStreamHandler(t, hub)
	client, _ := openStream(t, h, "/api/stream?topics=alarms", testAdminToken, nil)
	defer client.close()
	if ready := client.nextDataFrame(t, time.Second); ready.event != "ready" {
		t.Fatalf("ready = %+v", ready)
	}
	hub.Publish("audit.events", map[string]any{"count": 1})
	hub.Publish("incident.opened", map[string]any{"incident_id": "inc1"})
	hub.Publish("settings.changed", map[string]any{"scope": "timezone"})
	frame := client.nextDataFrame(t, time.Second)
	if frame.id != "2" || frame.event != "incident.opened" {
		t.Fatalf("filtered frame = %+v, want incident.opened id 2", frame)
	}
}

func TestStreamLastEventIDReplayAndExpiredResync(t *testing.T) {
	t.Run("replay within ring from header", func(t *testing.T) {
		hub := newStreamHub(t)
		for i := 1; i <= 3; i++ {
			hub.Publish("incident.updated", map[string]any{"n": i})
		}
		h, _ := newStreamHandler(t, hub)
		client, _ := openStream(t, h, "/api/stream", testAdminToken, map[string]string{"Last-Event-ID": "1"})
		defer client.close()
		ready := client.nextDataFrame(t, time.Second)
		if ready.event != "ready" {
			t.Fatalf("ready = %+v", ready)
		}
		var readyData struct {
			ID uint64 `json:"id"`
		}
		if err := json.Unmarshal([]byte(ready.data), &readyData); err != nil || readyData.ID != 3 {
			t.Fatalf("ready data = %+v err=%v", readyData, err)
		}
		for _, wantID := range []string{"2", "3"} {
			f := client.nextDataFrame(t, time.Second)
			if f.id != wantID || f.event != "incident.updated" {
				t.Fatalf("replay frame = %+v, want id %s", f, wantID)
			}
		}
		hub.Publish("incident.updated", map[string]any{"n": 4})
		live := client.nextDataFrame(t, time.Second)
		if live.id != "4" || live.event != "incident.updated" {
			t.Fatalf("live frame = %+v, want id 4", live)
		}
	})

	t.Run("expired query id resyncs and continues live", func(t *testing.T) {
		hub := newStreamHub(t, stream.WithRingSize(2))
		for i := 1; i <= 4; i++ {
			hub.Publish("incident.updated", map[string]any{"n": i})
		}
		h, _ := newStreamHandler(t, hub)
		client, _ := openStream(t, h, "/api/stream?last_event_id=1", testAdminToken, nil)
		defer client.close()
		if ready := client.nextDataFrame(t, time.Second); ready.event != "ready" {
			t.Fatalf("ready = %+v", ready)
		}
		resync := client.nextDataFrame(t, time.Second)
		if resync.event != "resync" {
			t.Fatalf("resync frame = %+v", resync)
		}
		env := decodeEnvelope(t, resync)
		if env.Type != "resync" || env.Data["reason"] != "last_event_id_expired" {
			t.Fatalf("resync envelope = %+v", env)
		}
		hub.Publish("incident.updated", map[string]any{"n": 5})
		live := client.nextDataFrame(t, time.Second)
		if live.id != "5" || live.event != "incident.updated" {
			t.Fatalf("live after resync = %+v", live)
		}
	})
}

func TestStreamHeartbeatPing(t *testing.T) {
	hub := newStreamHub(t)
	h, _ := newStreamHandler(t, hub, api.WithStreamHeartbeat(15*time.Millisecond))
	client, _ := openStream(t, h, "/api/stream", testAdminToken, nil)
	defer client.close()
	if ready := client.nextDataFrame(t, time.Second); ready.event != "ready" {
		t.Fatalf("ready = %+v", ready)
	}
	deadline := time.Now().Add(time.Second)
	for {
		if time.Now().After(deadline) {
			t.Fatal("timed out waiting for ping comment")
		}
		frame := client.nextFrame(t, time.Until(deadline))
		if frame.hasPing() {
			return
		}
	}
}

type controllableWriter struct {
	mu       sync.Mutex
	header   http.Header
	buf      bytes.Buffer
	status   int
	blocking atomic.Bool
	blocked  chan struct{}
	release  chan struct{}
}

func newControllableWriter() *controllableWriter {
	return &controllableWriter{header: make(http.Header), blocked: make(chan struct{}, 1), release: make(chan struct{})}
}

func (w *controllableWriter) Header() http.Header { return w.header }

func (w *controllableWriter) WriteHeader(code int) {
	w.mu.Lock()
	w.status = code
	w.mu.Unlock()
}

func (w *controllableWriter) Write(p []byte) (int, error) {
	if w.blocking.Load() {
		select {
		case w.blocked <- struct{}{}:
		default:
		}
		<-w.release
	}
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.status == 0 {
		w.status = http.StatusOK
	}
	return w.buf.Write(p)
}

func (w *controllableWriter) Flush() {}

func (w *controllableWriter) String() string {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.buf.String()
}

func TestStreamSlowSubscriberGetsResyncWithoutBlockingPublishers(t *testing.T) {
	hub := newStreamHub(t, stream.WithBufferSize(1))
	h, _ := newStreamHandler(t, hub)
	w := newControllableWriter()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	req := httptest.NewRequest(http.MethodGet, "/api/stream", nil).WithContext(ctx)
	req.Host = "127.0.0.1:8080"
	req.Header.Set("Authorization", "Bearer "+testAdminToken)
	done := make(chan struct{})
	go func() {
		h.ServeHTTP(w, req)
		close(done)
	}()
	waitStreamFor(t, "ready frame", func() bool { return strings.Contains(w.String(), "event: ready") })

	w.blocking.Store(true)
	hub.Publish("incident.opened", map[string]any{"incident_id": "1"})
	select {
	case <-w.blocked:
	case <-time.After(time.Second):
		t.Fatal("handler did not block on the slow writer")
	}
	published := make(chan struct{})
	go func() {
		hub.Publish("incident.opened", map[string]any{"incident_id": "2"})
		hub.Publish("incident.opened", map[string]any{"incident_id": "3"})
		close(published)
	}()
	select {
	case <-published:
	case <-time.After(time.Second):
		t.Fatal("publishers blocked on the slow subscriber")
	}
	w.blocking.Store(false)
	close(w.release)
	waitStreamFor(t, "slow_consumer resync", func() bool { return strings.Contains(w.String(), "slow_consumer") })
	body := w.String()
	if !strings.Contains(body, "event: resync") {
		t.Fatalf("stream body missing resync frame: %q", body)
	}
	cancel()
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("stream handler did not exit after cancel")
	}
	waitStreamFor(t, "subscriber cleanup", func() bool { return hub.SubscriberCount() == 0 })
}

func TestStreamDisconnectCleansUpAndSubscriberCap(t *testing.T) {
	hub := newStreamHub(t, stream.WithMaxSubscribers(1))
	h, _ := newStreamHandler(t, hub)
	srv := httptest.NewServer(h)
	t.Cleanup(srv.Close)

	first, resp := startSSEClient(t, srv, "/api/stream", testAdminToken, nil)
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("first stream status = %d", resp.StatusCode)
	}
	if ready := first.nextDataFrame(t, time.Second); ready.event != "ready" {
		t.Fatalf("first ready = %+v", ready)
	}
	if got := hub.SubscriberCount(); got != 1 {
		t.Fatalf("subscriber count = %d, want 1", got)
	}

	req, err := http.NewRequest(http.MethodGet, srv.URL+"/api/stream", nil)
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Authorization", "Bearer "+testAdminToken)
	second, err := srv.Client().Do(req)
	if err != nil {
		t.Fatal(err)
	}
	_ = second.Body.Close()
	if second.StatusCode != http.StatusServiceUnavailable {
		t.Fatalf("capped stream status = %d, want 503", second.StatusCode)
	}

	first.close()
	waitStreamFor(t, "disconnect cleanup", func() bool { return hub.SubscriberCount() == 0 })

	third, resp3 := startSSEClient(t, srv, "/api/stream", testAdminToken, nil)
	defer third.close()
	if resp3.StatusCode != http.StatusOK {
		t.Fatalf("third stream status = %d, want 200", resp3.StatusCode)
	}
	if ready := third.nextDataFrame(t, time.Second); ready.event != "ready" {
		t.Fatalf("third ready = %+v", ready)
	}
}
