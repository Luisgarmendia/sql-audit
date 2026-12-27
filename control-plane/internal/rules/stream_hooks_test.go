package rules

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/stream"
)

func nextRuleEvent(t *testing.T, sub *stream.Subscriber) stream.Event {
	t.Helper()
	select {
	case ev := <-sub.Events():
		return ev
	case <-time.After(time.Second):
		t.Fatal("timed out waiting for rules hub event")
		return stream.Event{}
	}
}

func TestEnginePublishesIncidentLifecycleEvents(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	hub := stream.NewHub()
	t.Cleanup(hub.Close)
	sub, err := hub.Subscribe(stream.SubscribeOptions{Topics: []string{"alarms"}})
	if err != nil {
		t.Fatal(err)
	}
	defer hub.Unsubscribe(sub.Sub)
	e := engine(f, &recorder{})
	e.Hub = hub
	e.Clock = func() time.Time { return now }

	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	ev := nextRuleEvent(t, sub.Sub)
	if ev.Type != "incident.opened" || ev.Data["rule_name"] != "failed logins" ||
		ev.Data["status"] != "open" || ev.Data["event_count"] != 5 {
		t.Fatalf("opened event = %q %#v", ev.Type, ev.Data)
	}

	f.failures("alice", "i1", 1, now.Add(-500*time.Millisecond))
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	ev = nextRuleEvent(t, sub.Sub)
	if ev.Type != "incident.updated" || ev.Data["status"] != "open" || ev.Data["event_count"] != 6 {
		t.Fatalf("updated event = %q %#v", ev.Type, ev.Data)
	}

	if err := e.Evaluate(ctx, now.Add(11*time.Minute)); err != nil {
		t.Fatal(err)
	}
	ev = nextRuleEvent(t, sub.Sub)
	if ev.Type != "incident.closed" || ev.Data["status"] != "resolved" || ev.Data["event_count"] != 6 {
		t.Fatalf("closed event = %q %#v", ev.Type, ev.Data)
	}
}

func TestEngineWakeEvaluatesBeforeLongTicker(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	f.rule("log", "", true)
	f.failures("alice", "i1", 5, now.Add(-time.Second))
	rec := &recorder{}
	e := engine(f, rec)
	e.Clock = func() time.Time { return now }
	runCtx, cancel := context.WithCancel(ctx)
	done := make(chan error, 1)
	go func() { done <- e.Run(runCtx, time.Hour) }()
	deadline := time.Now().Add(2 * time.Second)
	for rec.count() < 1 && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
	if rec.count() != 1 {
		cancel()
		<-done
		t.Fatalf("initial evaluation notifications = %d, want 1", rec.count())
	}
	f.failures("bob", "i1", 5, now.Add(-time.Second))
	e.Wake()
	deadline = time.Now().Add(2 * time.Second)
	for rec.count() < 2 && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
	cancel()
	if err := <-done; !errors.Is(err, context.Canceled) {
		t.Fatalf("run err = %v", err)
	}
	if rec.count() != 2 {
		t.Fatalf("notifications after Wake = %d, want 2", rec.count())
	}
}
