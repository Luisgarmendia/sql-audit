package ingest_test

import (
	"context"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/stream"
)

func nextIngestHubEvent(t *testing.T, sub *stream.Subscriber, timeout time.Duration) stream.Event {
	t.Helper()
	select {
	case ev := <-sub.Events():
		return ev
	case <-time.After(timeout):
		t.Fatal("timed out waiting for ingest hub event")
		return stream.Event{}
	}
}

func TestReportEventsPublishesCoalescedAuditAndNotifiesListener(t *testing.T) {
	ctx := context.Background()
	hub := stream.NewHub(stream.WithCoalesceWindow(10 * time.Millisecond))
	t.Cleanup(hub.Close)
	sub, err := hub.Subscribe(stream.SubscribeOptions{Topics: []string{"audit"}})
	if err != nil {
		t.Fatal(err)
	}
	defer hub.Unsubscribe(sub.Sub)

	var mu sync.Mutex
	type wake struct {
		instance string
		count    int
	}
	var wakes []wake
	c, _ := setupWith(t, true, ingest.WithEventPublisher(hub), ingest.WithEventsListener(func(instance string, count int) {
		mu.Lock()
		wakes = append(wakes, wake{instance, count})
		mu.Unlock()
	}))
	streamClient, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := streamClient.Send(ev("s1", 1)); err != nil {
		t.Fatal(err)
	}
	if err := streamClient.Send(ev("s2", 2)); err != nil {
		t.Fatal(err)
	}
	if _, err := streamClient.CloseAndRecv(); err != nil {
		t.Fatal(err)
	}

	got := nextIngestHubEvent(t, sub.Sub, time.Second)
	if got.Type != "audit.events" {
		t.Fatalf("event type = %q, want audit.events", got.Type)
	}
	if got.Data["instance_id"] != "inst1" || got.Data["count"] != 2 {
		t.Fatalf("audit.events payload = %#v", got.Data)
	}
	mu.Lock()
	defer mu.Unlock()
	if len(wakes) != 1 || wakes[0].instance != "inst1" || wakes[0].count != 2 {
		t.Fatalf("listener calls = %+v, want one inst1/2", wakes)
	}
}

func TestHeartbeatPublishesAgentStatusOnTransition(t *testing.T) {
	ctx := context.Background()
	hub := stream.NewHub()
	t.Cleanup(hub.Close)
	sub, err := hub.Subscribe(stream.SubscribeOptions{Topics: []string{"agents"}})
	if err != nil {
		t.Fatal(err)
	}
	defer hub.Unsubscribe(sub.Sub)
	c, _ := setupWith(t, true, ingest.WithEventPublisher(hub))
	for i := 0; i < 2; i++ {
		if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.2.3"}); err != nil {
			t.Fatal(err)
		}
	}
	got := nextIngestHubEvent(t, sub.Sub, time.Second)
	if got.Type != "agent.status" || got.Data["agent_id"] != "inst1" ||
		got.Data["instance_id"] != "inst1" || got.Data["status"] != "online" {
		t.Fatalf("agent.status payload = %q %#v", got.Type, got.Data)
	}
	select {
	case ev := <-sub.Sub.Events():
		t.Fatalf("heartbeat without transition published another event: %+v", ev)
	case <-time.After(25 * time.Millisecond):
	}
}
