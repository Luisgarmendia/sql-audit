// Package stream implements the in-process event hub behind the operator SSE
// stream. It is deliberately transport-light: publishers call Publish and
// subscribers receive bounded, ordered events with replay from a ring buffer.
package stream

import (
	"errors"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	// DefaultRingSize is how many recent events are kept for Last-Event-ID replay.
	DefaultRingSize = 512
	// DefaultBufferSize is the per-subscriber queue bound.
	DefaultBufferSize = 64
	// DefaultMaxSubscribers caps concurrent stream subscribers.
	DefaultMaxSubscribers = 64
	// DefaultCoalesceWindow is how often coalesced audit events are flushed.
	DefaultCoalesceWindow = 500 * time.Millisecond

	// ResyncLastEventIDExpired is the resync reason when replay is impossible.
	ResyncLastEventIDExpired = "last_event_id_expired"
	// ResyncSlowConsumer is the resync reason when a subscriber fell behind.
	ResyncSlowConsumer = "slow_consumer"
)

var (
	// ErrTooManySubscribers reports that the hub subscriber cap was reached.
	ErrTooManySubscribers = errors.New("too many stream subscribers")
	// ErrHubClosed reports that the hub no longer accepts subscribers.
	ErrHubClosed = errors.New("event hub closed")
)

// Event is one published event with its monotonic id and resolved topic.
type Event struct {
	ID    uint64
	Type  string
	Topic string
	TS    time.Time
	Data  map[string]any
}

// TopicFor maps an event type to its contract topic.
func TopicFor(eventType string) string {
	switch {
	case eventType == "audit.events":
		return "audit"
	case strings.HasPrefix(eventType, "incident."):
		return "alarms"
	case eventType == "agent.status":
		return "agents"
	case strings.HasPrefix(eventType, "backup."):
		return "backups"
	case eventType == "report.generated":
		return "reports"
	case eventType == "archive.updated":
		return "archive"
	case strings.HasPrefix(eventType, "integrity."):
		return "integrity"
	case eventType == "settings.changed":
		return "settings"
	case eventType == "security.changed":
		return "security"
	case eventType == "resync":
		return ""
	}
	if i := strings.IndexByte(eventType, '.'); i > 0 {
		return eventType[:i]
	}
	return ""
}

// Option configures a Hub.
type Option func(*options)

type options struct {
	ringSize       int
	bufferSize     int
	maxSubscribers int
	coalesceWindow time.Duration
	now            func() time.Time
}

// WithRingSize changes the replay ring capacity (minimum 1).
func WithRingSize(n int) Option {
	return func(o *options) {
		if n > 0 {
			o.ringSize = n
		}
	}
}

// WithBufferSize changes the per-subscriber event queue capacity (minimum 1).
func WithBufferSize(n int) Option {
	return func(o *options) {
		if n > 0 {
			o.bufferSize = n
		}
	}
}

// WithMaxSubscribers changes the concurrent subscriber cap (minimum 1).
func WithMaxSubscribers(n int) Option {
	return func(o *options) {
		if n > 0 {
			o.maxSubscribers = n
		}
	}
}

// WithCoalesceWindow changes the audit.events coalescing window.
func WithCoalesceWindow(d time.Duration) Option {
	return func(o *options) {
		if d > 0 {
			o.coalesceWindow = d
		}
	}
}

// WithClock replaces the timestamp source, mainly for deterministic tests.
func WithClock(now func() time.Time) Option {
	return func(o *options) {
		if now != nil {
			o.now = now
		}
	}
}

// Hub is a non-blocking in-process fan-out hub with replay.
type Hub struct {
	ringSize       int
	bufferSize     int
	maxSubscribers int
	coalesceWindow time.Duration
	now            func() time.Time

	mu     sync.Mutex
	head   uint64
	ring   []Event
	subs   map[*Subscriber]struct{}
	closed atomic.Bool

	closing   atomic.Bool
	closeOnce sync.Once

	coalesceMu   sync.Mutex
	auditPending map[string]int
	auditArmed   bool
	auditStarted bool
	auditStop    chan struct{}
	auditDone    chan struct{}
	auditWake    chan struct{}
}

// NewHub builds a hub with the given options.
func NewHub(opts ...Option) *Hub {
	o := options{
		ringSize:       DefaultRingSize,
		bufferSize:     DefaultBufferSize,
		maxSubscribers: DefaultMaxSubscribers,
		coalesceWindow: DefaultCoalesceWindow,
		now:            time.Now,
	}
	for _, opt := range opts {
		if opt != nil {
			opt(&o)
		}
	}
	return &Hub{
		ringSize:       o.ringSize,
		bufferSize:     o.bufferSize,
		maxSubscribers: o.maxSubscribers,
		coalesceWindow: o.coalesceWindow,
		now:            o.now,
		subs:           make(map[*Subscriber]struct{}),
		auditPending:   make(map[string]int),
	}
}

// Now returns the hub clock in UTC.
func (h *Hub) Now() time.Time {
	if h == nil {
		return time.Now().UTC()
	}
	return h.now().UTC()
}

// Head returns the last published event id.
func (h *Hub) Head() uint64 {
	if h == nil {
		return 0
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.head
}

// SubscriberCount returns the current number of live subscribers.
func (h *Hub) SubscriberCount() int {
	if h == nil {
		return 0
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	return len(h.subs)
}

// Subscriber is one bounded stream subscription.
type Subscriber struct {
	events     chan Event
	overflow   chan struct{}
	overflowed atomic.Bool
	done       chan struct{}
	topics     map[string]bool
	closeOnce  sync.Once
}

// Events returns the live event queue.
func (s *Subscriber) Events() <-chan Event { return s.events }

// Done is closed when the subscriber is removed or the hub closes.
func (s *Subscriber) Done() <-chan struct{} { return s.done }

// OverflowSignal fires once when the bounded queue overflows.
func (s *Subscriber) OverflowSignal() <-chan struct{} { return s.overflow }

// Overflowed reports whether events were dropped since the last ClearOverflow.
func (s *Subscriber) Overflowed() bool { return s.overflowed.Load() }

// ClearOverflow resets the overflow flag after the reader emitted a resync.
func (s *Subscriber) ClearOverflow() { s.overflowed.Store(false) }

func (s *Subscriber) close() {
	s.closeOnce.Do(func() { close(s.done) })
}

func (s *Subscriber) send(ev Event) {
	if s.topics != nil && !s.topics[ev.Topic] {
		return
	}
	select {
	case s.events <- ev:
	default:
		if s.overflowed.CompareAndSwap(false, true) {
			select {
			case s.overflow <- struct{}{}:
			default:
			}
		}
	}
}

// SubscribeOptions selects topics and optional replay for one subscription.
type SubscribeOptions struct {
	Topics         []string
	LastEventID    uint64
	HasLastEventID bool
}

// Subscription is the result of Subscribe: the live subscriber, current head,
// replay events and an optional resync reason.
type Subscription struct {
	Sub          *Subscriber
	Head         uint64
	Replay       []Event
	ResyncReason string
}

func topicSet(topics []string) map[string]bool {
	var set map[string]bool
	for _, raw := range topics {
		t := strings.TrimSpace(raw)
		if t == "" {
			continue
		}
		if set == nil {
			set = make(map[string]bool)
		}
		set[t] = true
	}
	return set
}

// Subscribe registers a live subscriber atomically with replay selection so no
// event is lost or duplicated between replay and live delivery.
func (h *Hub) Subscribe(opts SubscribeOptions) (Subscription, error) {
	if h == nil {
		return Subscription{}, ErrHubClosed
	}
	topics := topicSet(opts.Topics)
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.closed.Load() {
		return Subscription{}, ErrHubClosed
	}
	if len(h.subs) >= h.maxSubscribers {
		return Subscription{}, ErrTooManySubscribers
	}
	var replay []Event
	resync := ""
	if opts.HasLastEventID {
		last := opts.LastEventID
		switch {
		case last > h.head:
			resync = ResyncLastEventIDExpired
		case last == h.head:
		case len(h.ring) == 0 || last+1 < h.ring[0].ID:
			resync = ResyncLastEventIDExpired
		default:
			for _, ev := range h.ring {
				if ev.ID <= last {
					continue
				}
				if topics != nil && !topics[ev.Topic] {
					continue
				}
				replay = append(replay, ev)
			}
		}
	}
	sub := &Subscriber{
		events:   make(chan Event, h.bufferSize),
		overflow: make(chan struct{}, 1),
		done:     make(chan struct{}),
		topics:   topics,
	}
	h.subs[sub] = struct{}{}
	return Subscription{Sub: sub, Head: h.head, Replay: replay, ResyncReason: resync}, nil
}

// Unsubscribe removes a subscriber and closes its Done channel. It is safe to
// call more than once and while events are being published.
func (h *Hub) Unsubscribe(sub *Subscriber) {
	if h == nil || sub == nil {
		return
	}
	h.mu.Lock()
	if _, ok := h.subs[sub]; ok {
		delete(h.subs, sub)
		sub.close()
	}
	h.mu.Unlock()
}

// Publish appends one event and delivers it non-blockingly to live subscribers.
// A nil or closing hub is a no-op.
func (h *Hub) Publish(eventType string, data map[string]any) {
	if h == nil || h.closing.Load() {
		return
	}
	h.publishInternal(eventType, data)
}

func (h *Hub) publishInternal(eventType string, data map[string]any) Event {
	if h == nil || h.closed.Load() {
		return Event{}
	}
	if data == nil {
		data = map[string]any{}
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.closed.Load() {
		return Event{}
	}
	h.head++
	ev := Event{ID: h.head, Type: eventType, Topic: TopicFor(eventType), TS: h.now().UTC(), Data: data}
	if len(h.ring) >= h.ringSize {
		copy(h.ring, h.ring[1:])
		h.ring[len(h.ring)-1] = ev
	} else {
		h.ring = append(h.ring, ev)
	}
	for sub := range h.subs {
		sub.send(ev)
	}
	return ev
}

// PublishAuditEvents accumulates audit event counts and publishes coalesced
// audit.events frames on the configured window. Pending counts are also flushed
// when the hub closes.
func (h *Hub) PublishAuditEvents(instanceID string, count int) {
	if h == nil || count <= 0 || h.closing.Load() {
		return
	}
	h.coalesceMu.Lock()
	defer h.coalesceMu.Unlock()
	if h.closing.Load() || h.closed.Load() {
		return
	}
	if h.auditPending == nil {
		h.auditPending = make(map[string]int)
	}
	h.auditPending[instanceID] += count
	if !h.auditStarted {
		h.auditStarted = true
		h.auditStop = make(chan struct{})
		h.auditDone = make(chan struct{})
		h.auditWake = make(chan struct{}, 1)
		go h.runCoalescer(h.coalesceWindow, h.auditWake, h.auditStop, h.auditDone)
	}
	if !h.auditArmed {
		h.auditArmed = true
		select {
		case h.auditWake <- struct{}{}:
		default:
		}
	}
}

func (h *Hub) runCoalescer(window time.Duration, wake <-chan struct{}, stop <-chan struct{}, done chan<- struct{}) {
	defer close(done)
	var timer *time.Timer
	var timerC <-chan time.Time
	arm := func() {
		if timer == nil {
			timer = time.NewTimer(window)
		} else {
			if !timer.Stop() {
				select {
				case <-timer.C:
				default:
				}
			}
			timer.Reset(window)
		}
		timerC = timer.C
	}
	for {
		select {
		case <-stop:
			if timer != nil {
				timer.Stop()
			}
			h.flushAuditPending()
			return
		case <-wake:
			if timerC == nil {
				arm()
			}
		case <-timerC:
			timerC = nil
			h.flushAuditPending()
			h.coalesceMu.Lock()
			if len(h.auditPending) > 0 {
				h.auditArmed = true
				h.coalesceMu.Unlock()
				arm()
			} else {
				h.auditArmed = false
				h.coalesceMu.Unlock()
			}
		}
	}
}

func (h *Hub) flushAuditPending() {
	h.coalesceMu.Lock()
	if len(h.auditPending) == 0 {
		h.auditArmed = false
		h.coalesceMu.Unlock()
		return
	}
	batch := h.auditPending
	h.auditPending = make(map[string]int)
	h.coalesceMu.Unlock()

	keys := make([]string, 0, len(batch))
	for id := range batch {
		keys = append(keys, id)
	}
	sort.Strings(keys)
	for _, id := range keys {
		data := map[string]any{"count": batch[id]}
		if id != "" {
			data["instance_id"] = id
		}
		h.publishInternal("audit.events", data)
	}

	h.coalesceMu.Lock()
	if len(h.auditPending) == 0 {
		h.auditArmed = false
	}
	h.coalesceMu.Unlock()
}

// Close flushes pending coalesced audit events, closes all subscribers and
// rejects further publishes. It is idempotent.
func (h *Hub) Close() {
	if h == nil {
		return
	}
	h.closeOnce.Do(func() {
		h.closing.Store(true)
		h.coalesceMu.Lock()
		stop, done := h.auditStop, h.auditDone
		h.coalesceMu.Unlock()
		if stop != nil {
			close(stop)
			<-done
		}
		h.closed.Store(true)
		h.mu.Lock()
		for sub := range h.subs {
			sub.close()
		}
		h.subs = make(map[*Subscriber]struct{})
		h.mu.Unlock()
	})
}
