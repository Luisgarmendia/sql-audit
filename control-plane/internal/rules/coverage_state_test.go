package rules

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func coverageRule(t *testing.T, f *fixture) store.AlarmRule {
	t.Helper()
	r, err := f.s.CreateRule(context.Background(), store.AlarmRule{
		Name: "coverage state", Filter: store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 600,
		NotifyChannel: "log", Enabled: true,
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	return r
}

// seedCoverageEvents stores events and records them as covered by one resolved
// incident of r for groupKey, so pruning can remove the coverage.
func seedCoverageEvents(t *testing.T, f *fixture, r store.AlarmRule, groupKey string, events []store.Event) {
	t.Helper()
	ctx := context.Background()
	if len(events) == 0 {
		t.Fatal("seedCoverageEvents needs at least one event")
	}
	from, to := events[0].OccurredAt, events[0].OccurredAt.Add(time.Second)
	for i := range events {
		events[i].InstanceID = "i1"
		events[i].Engine = "sqlserver"
		events[i].Category = "login"
		events[i].Action = "LOGIN_FAILED"
		events[i].Principal = "alice"
		events[i].Severity = "info"
		events[i].SessionID = "s"
		events[i].Raw = "{}"
		if events[i].ReceivedAt.IsZero() {
			events[i].ReceivedAt = events[i].OccurredAt
		}
		f.seq++
		events[i].SequenceNo = f.seq
		if events[i].OccurredAt.Before(from) {
			from = events[i].OccurredAt
		}
		if !events[i].OccurredAt.Before(to) {
			to = events[i].OccurredAt.Add(time.Second)
		}
	}
	if _, _, _, err := f.s.InsertBatch(ctx, events); err != nil {
		t.Fatal(err)
	}
	inc, err := f.s.OpenIncident(ctx, r.ID, groupKey, len(events), now, now)
	if err != nil {
		t.Fatal(err)
	}
	if err := f.s.CoverIncident(ctx, r, inc.ID, groupKey, from, to); err != nil {
		t.Fatal(err)
	}
	if err := f.s.ResolveIncidentBy(ctx, inc.ID, "ana", now.Add(time.Second)); err != nil {
		t.Fatal(err)
	}
}

func oldEvents(prefix string, n int, at time.Time) []store.Event {
	events := make([]store.Event, n)
	for i := range events {
		events[i] = store.Event{ID: fmt.Sprintf("%s%06d", prefix, i), OccurredAt: at}
	}
	return events
}

// One tick drains more than the old 100-row step while staying bounded.
func TestPruneBacklogDrainsPerTick(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	r := coverageRule(t, f)
	groupKey, err := store.GroupKey(r.GroupBy, []string{"alice"})
	if err != nil {
		t.Fatal(err)
	}
	events := oldEvents("b", 250, now.Add(-8*24*time.Hour))
	seedCoverageEvents(t, f, r, groupKey, events)
	e := engine(f, &recorder{})
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if e.pruneAt != (store.CoverageCursor{}) {
		t.Fatalf("prune cursor after one tick = %+v, want zero: the 250-row backlog must drain in one tick", e.pruneAt)
	}
}

// The per-tick work is bounded: more than the budget stays for the next tick,
// which resumes from the saved cursor instead of starting over.
func TestPruneBudgetIsBoundedAndResumes(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	r := coverageRule(t, f)
	groupKey, err := store.GroupKey(r.GroupBy, []string{"alice"})
	if err != nil {
		t.Fatal(err)
	}
	seedCoverageEvents(t, f, r, groupKey, oldEvents("b", pruneBudget+200, now.Add(-8*24*time.Hour)))
	e := engine(f, &recorder{})
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if e.pruneAt == (store.CoverageCursor{}) {
		t.Fatal("the whole backlog was pruned in one tick: work per tick is not bounded by the budget")
	}
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if e.pruneAt != (store.CoverageCursor{}) {
		t.Fatalf("prune cursor after second tick = %+v, want zero", e.pruneAt)
	}
}

// A recreated engine resumes the saved cursor: leading rows that pruning keeps
// would consume the budget again if the cursor restarted at zero.
func TestPruneCursorResumesAfterRestart(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	r := coverageRule(t, f)
	groupKey, err := store.GroupKey(r.GroupBy, []string{"alice"})
	if err != nil {
		t.Fatal(err)
	}
	const keptRows, oldRows = 200, 1750
	events := make([]store.Event, 0, keptRows+oldRows)
	events = append(events, oldEvents("a", keptRows, now.Add(-time.Hour))...)
	events = append(events, oldEvents("b", oldRows, now.Add(-8*24*time.Hour))...)
	seedCoverageEvents(t, f, r, groupKey, events)

	first := engine(f, &recorder{})
	if err := first.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if first.pruneAt == (store.CoverageCursor{}) {
		t.Fatal("first tick finished the backlog in one tick: budget is not bounded")
	}
	if saved, err := f.s.LoadCoverageCursor(ctx); err != nil || saved != first.pruneAt {
		t.Fatalf("persisted cursor = %+v, %v; want %+v", saved, err, first.pruneAt)
	}
	restarted := engine(f, &recorder{})
	if err := restarted.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	if restarted.pruneAt != (store.CoverageCursor{}) {
		t.Fatalf("prune cursor after restart = %+v, want zero (resumed at %+v)", restarted.pruneAt, first.pruneAt)
	}
	if saved, err := f.s.LoadCoverageCursor(ctx); err != nil || saved != (store.CoverageCursor{}) {
		t.Fatalf("persisted cursor after restart = %+v, %v; want zero", saved, err)
	}
}

// A clock moved backwards after coverage was pruned cannot bring the event back
// into a window or repeat the alert, even across a restart.
func TestClockBackwardsDoesNotRealertPrunedEvent(t *testing.T) {
	ctx := context.Background()
	f := newFixture(t)
	r := coverageRule(t, f)
	eventAt := now.Add(-30 * time.Second)
	f.event("alice", "i1", "LOGIN_FAILED", eventAt)
	rec := &recorder{}
	e := engine(f, rec)
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	f.expect(r, rec, 1, 1, "first alert")
	f.resolveActive(r, now.Add(time.Second))

	far := now.Add(7*24*time.Hour + 2*time.Minute)
	if err := e.Evaluate(ctx, far); err != nil {
		t.Fatal(err)
	}
	f.expect(r, rec, 1, 1, "after coverage prune")
	groups, err := f.s.CountGroups(ctx, r, eventAt.Add(-time.Second), eventAt.Add(time.Second))
	if err != nil || len(groups) != 1 {
		t.Fatalf("pruned event coverage: groups = %+v, err = %v; want the event uncovered so the test is not vacuous", groups, err)
	}

	// The clock returns to the event's window after the watermark moved on.
	if err := e.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	f.expect(r, rec, 1, 1, "clock moved backwards")
	restarted := engine(f, rec)
	if err := restarted.Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	f.expect(r, rec, 1, 1, "restart with clock moved backwards")
}
