package stream_test

import (
	"errors"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/stream"
)

func nextEvent(t *testing.T, sub *stream.Subscriber, timeout time.Duration) stream.Event {
	t.Helper()
	select {
	case ev := <-sub.Events():
		return ev
	case <-time.After(timeout):
		t.Fatal("timed out waiting for stream event")
		return stream.Event{}
	}
}

func waitSubscribers(t *testing.T, h *stream.Hub, want int) {
	t.Helper()
	deadline := time.Now().Add(time.Second)
	for h.SubscriberCount() != want {
		if time.Now().After(deadline) {
			t.Fatalf("subscriber count = %d, want %d", h.SubscriberCount(), want)
		}
		time.Sleep(time.Millisecond)
	}
}

func TestPublishAssignsMonotonicIDsTypesAndTopics(t *testing.T) {
	fixed := time.Date(2026, 6, 1, 10, 20, 30, 0, time.UTC)
	h := stream.NewHub(stream.WithClock(func() time.Time { return fixed }))
	t.Cleanup(h.Close)
	sub, err := h.Subscribe(stream.SubscribeOptions{})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(sub.Sub)
	h.Publish("audit.events", map[string]any{"instance_id": "i1", "count": 2})
	h.Publish("incident.opened", map[string]any{"incident_id": "inc1"})
	first := nextEvent(t, sub.Sub, time.Second)
	second := nextEvent(t, sub.Sub, time.Second)
	if first.ID != 1 || second.ID != 2 {
		t.Fatalf("ids = %d,%d, want 1,2", first.ID, second.ID)
	}
	if first.Type != "audit.events" || first.Topic != "audit" {
		t.Fatalf("first type/topic = %q/%q", first.Type, first.Topic)
	}
	if second.Type != "incident.opened" || second.Topic != "alarms" {
		t.Fatalf("second type/topic = %q/%q", second.Type, second.Topic)
	}
	if !first.TS.Equal(fixed) || !second.TS.Equal(fixed) {
		t.Fatalf("ts = %v,%v, want %v", first.TS, second.TS, fixed)
	}
	if first.Data["instance_id"] != "i1" || first.Data["count"] != 2 {
		t.Fatalf("first data = %#v", first.Data)
	}
	if h.Head() != 2 {
		t.Fatalf("head = %d, want 2", h.Head())
	}
	if h.Now() != fixed {
		t.Fatalf("now = %v, want %v", h.Now(), fixed)
	}
}

func TestSubscribeReplaysWithinRingAndResyncsExpired(t *testing.T) {
	h := stream.NewHub(stream.WithRingSize(3))
	t.Cleanup(h.Close)
	for i := 0; i < 5; i++ {
		h.Publish("incident.updated", map[string]any{"n": i})
	}
	sub, err := h.Subscribe(stream.SubscribeOptions{LastEventID: 2, HasLastEventID: true})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(sub.Sub)
	if sub.Head != 5 {
		t.Fatalf("head = %d, want 5", sub.Head)
	}
	if sub.ResyncReason != "" {
		t.Fatalf("resync reason = %q, want empty", sub.ResyncReason)
	}
	if len(sub.Replay) != 3 {
		t.Fatalf("replay len = %d, want 3 (%+v)", len(sub.Replay), sub.Replay)
	}
	for i, ev := range sub.Replay {
		if want := uint64(i + 3); ev.ID != want {
			t.Fatalf("replay[%d].id = %d, want %d", i, ev.ID, want)
		}
	}

	// At head replay is empty and no resync.
	atHead, err := h.Subscribe(stream.SubscribeOptions{LastEventID: 5, HasLastEventID: true})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(atHead.Sub)
	if len(atHead.Replay) != 0 || atHead.ResyncReason != "" {
		t.Fatalf("at-head replay = %+v, resync = %q", atHead.Replay, atHead.ResyncReason)
	}

	// Too old for the ring.
	expired, err := h.Subscribe(stream.SubscribeOptions{LastEventID: 1, HasLastEventID: true})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(expired.Sub)
	if expired.ResyncReason != "last_event_id_expired" {
		t.Fatalf("expired resync = %q", expired.ResyncReason)
	}
	if len(expired.Replay) != 0 {
		t.Fatalf("expired replay = %+v, want empty", expired.Replay)
	}

	// Ahead of this hub (for example after a server restart): replay is impossible.
	ahead, err := h.Subscribe(stream.SubscribeOptions{LastEventID: 99, HasLastEventID: true})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(ahead.Sub)
	if ahead.ResyncReason != "last_event_id_expired" || len(ahead.Replay) != 0 {
		t.Fatalf("ahead resync=%q replay=%+v", ahead.ResyncReason, ahead.Replay)
	}
}

func TestTopicFilterAppliesToLiveAndReplay(t *testing.T) {
	h := stream.NewHub()
	t.Cleanup(h.Close)
	sub, err := h.Subscribe(stream.SubscribeOptions{Topics: []string{"alarms"}})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(sub.Sub)
	h.Publish("audit.events", map[string]any{"count": 1})               // id 1, filtered
	h.Publish("incident.opened", map[string]any{"incident_id": "inc1"}) // id 2
	h.Publish("settings.changed", map[string]any{"scope": "timezone"})  // id 3, filtered
	got := nextEvent(t, sub.Sub, time.Second)
	if got.ID != 2 || got.Type != "incident.opened" {
		t.Fatalf("live event = %+v, want incident.opened id 2", got)
	}
	select {
	case ev := <-sub.Sub.Events():
		t.Fatalf("unexpected filtered event delivered: %+v", ev)
	case <-time.After(20 * time.Millisecond):
	}

	replay, err := h.Subscribe(stream.SubscribeOptions{
		Topics: []string{"alarms"}, LastEventID: 1, HasLastEventID: true,
	})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(replay.Sub)
	if len(replay.Replay) != 1 || replay.Replay[0].ID != 2 {
		t.Fatalf("filtered replay = %+v, want only id 2", replay.Replay)
	}
}

func TestSlowSubscriberOverflowsWithoutBlockingPublishers(t *testing.T) {
	h := stream.NewHub(stream.WithBufferSize(2))
	t.Cleanup(h.Close)
	subscription, err := h.Subscribe(stream.SubscribeOptions{})
	if err != nil {
		t.Fatal(err)
	}
	sub := subscription.Sub
	defer h.Unsubscribe(sub)
	done := make(chan struct{})
	go func() {
		defer close(done)
		for i := 0; i < 10; i++ {
			h.Publish("incident.updated", map[string]any{"n": i})
		}
	}()
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("Publish blocked on a slow subscriber")
	}
	if !sub.Overflowed() {
		t.Fatal("slow subscriber did not report overflow")
	}
	select {
	case <-sub.OverflowSignal():
	case <-time.After(time.Second):
		t.Fatal("slow subscriber did not signal overflow")
	}
	sub.ClearOverflow()
	if sub.Overflowed() {
		t.Fatal("overflow flag was not cleared")
	}
}

func TestSubscriberCapAndUnsubscribe(t *testing.T) {
	h := stream.NewHub(stream.WithMaxSubscribers(1))
	t.Cleanup(h.Close)
	first, err := h.Subscribe(stream.SubscribeOptions{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := h.Subscribe(stream.SubscribeOptions{}); !errors.Is(err, stream.ErrTooManySubscribers) {
		t.Fatalf("second subscribe err = %v, want ErrTooManySubscribers", err)
	}
	if h.SubscriberCount() != 1 {
		t.Fatalf("subscriber count = %d, want 1", h.SubscriberCount())
	}
	h.Unsubscribe(first.Sub)
	if h.SubscriberCount() != 0 {
		t.Fatalf("subscriber count after unsubscribe = %d, want 0", h.SubscriberCount())
	}
	select {
	case <-first.Sub.Done():
	default:
		t.Fatal("unsubscribed subscriber done channel is not closed")
	}
	second, err := h.Subscribe(stream.SubscribeOptions{})
	if err != nil {
		t.Fatalf("subscribe after unsubscribe: %v", err)
	}
	h.Unsubscribe(second.Sub)
}

func TestCoalesceAuditEventsAggregatesAndFlushesFinalOnClose(t *testing.T) {
	h := stream.NewHub(stream.WithCoalesceWindow(25 * time.Millisecond))
	t.Cleanup(h.Close)
	sub, err := h.Subscribe(stream.SubscribeOptions{Topics: []string{"audit"}})
	if err != nil {
		t.Fatal(err)
	}
	defer h.Unsubscribe(sub.Sub)
	h.PublishAuditEvents("i1", 2)
	h.PublishAuditEvents("i1", 3)
	h.PublishAuditEvents("i2", 1)
	got := map[string]int{}
	deadline := time.After(time.Second)
	for len(got) < 2 {
		select {
		case ev := <-sub.Sub.Events():
			if ev.Type != "audit.events" {
				t.Fatalf("event type = %q, want audit.events", ev.Type)
			}
			got[ev.Data["instance_id"].(string)] += ev.Data["count"].(int)
		case <-deadline:
			t.Fatalf("timed out waiting for coalesced audit events, got %v", got)
		}
	}
	if got["i1"] != 5 || got["i2"] != 1 {
		t.Fatalf("coalesced counts = %v, want i1=5 i2=1", got)
	}

	// A window longer than the test must still flush its pending count on Close.
	finalHub := stream.NewHub(stream.WithCoalesceWindow(time.Hour))
	finalSub, err := finalHub.Subscribe(stream.SubscribeOptions{Topics: []string{"audit"}})
	if err != nil {
		t.Fatal(err)
	}
	finalHub.PublishAuditEvents("i9", 7)
	finalHub.Close()
	select {
	case ev := <-finalSub.Sub.Events():
		if ev.Data["instance_id"] != "i9" || ev.Data["count"] != 7 {
			t.Fatalf("final coalesced event = %+v, want i9 count 7", ev)
		}
	case <-time.After(time.Second):
		t.Fatal("final coalesced audit event was lost on Close")
	}
}
