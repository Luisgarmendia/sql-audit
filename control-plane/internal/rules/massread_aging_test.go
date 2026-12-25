package rules

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestMassreadActiveIncidentEventCountTracksRelatedView(t *testing.T) {
	f := newFixture(t)
	window := 60
	limit := 10000
	r := f.activate("massread", TemplateInputs{RowsOver: &limit, WindowSeconds: &window})
	ctx := context.Background()
	db := "App"

	seq := uint64(0)
	addPair := func(tag string, batchAt time.Time) {
		t.Helper()
		seq++
		accessAt := batchAt.Add(-500 * time.Millisecond)
		access := store.Event{
			ID: "acc-" + tag, OccurredAt: accessAt, ReceivedAt: accessAt, InstanceID: "i1",
			DatabaseName: &db, Engine: "sql_server", Category: "dml", Action: "SELECT",
			Principal: "alice", ObjectName: strPtr("dbo.T" + tag), Success: true, Severity: "info",
			SessionID: "s", SequenceNo: seq, Raw: `{"connection_id":"c1"}`,
		}
		if err := f.s.Insert(ctx, access); err != nil {
			t.Fatal(err)
		}
		seq++
		batch := store.Event{
			ID: "bat-" + tag, OccurredAt: batchAt, ReceivedAt: batchAt, InstanceID: "i1",
			DatabaseName: &db, Engine: "sql_server", Category: "admin", Action: "BATCH_COMPLETED",
			Principal: "alice", ObjectName: &db, Success: true, Severity: "info",
			SessionID: "s", SequenceNo: seq,
			Raw: fmt.Sprintf(`{"connection_id":"c1","affected_rows":20000,"response_rows":20000,"duration_milliseconds":1000,"sequence_group_id":"%s"}`, "g"+tag),
		}
		if err := f.s.Insert(ctx, batch); err != nil {
			t.Fatal(err)
		}
	}

	opened := now
	addPair("old", opened.Add(-50*time.Second))
	addPair("new", opened.Add(-10*time.Second))
	rec := &recorder{}
	f.tick(rec, opened)

	readIncident := func(at time.Time) (store.Incident, int) {
		t.Helper()
		incs := f.incidents(r)
		if len(incs) != 1 || incs[0].Status == store.IncidentResolved {
			t.Fatalf("active incidents = %+v, want one active", incs)
		}
		inc := incs[0]
		from, to := store.IncidentRange(inc, r, at)
		_, total, err := f.s.IncidentEvents(ctx, store.IncidentScope{
			Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey, From: from, To: to,
		}, 100, 0)
		if err != nil {
			t.Fatal(err)
		}
		return inc, total
	}

	inc, total := readIncident(opened)
	if total != 2 || inc.EventCount != total {
		t.Fatalf("after open: event_count=%d related total=%d, want both 2", inc.EventCount, total)
	}

	// 20 s later the sliding window [now-window, now) has dropped the older
	// event, but the active incident range still starts at opened_at-window.
	later := opened.Add(20 * time.Second)
	f.tick(rec, later)
	inc, total = readIncident(later)
	if total != 2 {
		t.Fatalf("related events total after aging = %d, want 2", total)
	}
	if inc.EventCount != total {
		t.Fatalf("active event_count drifted to %d, related events total is %d", inc.EventCount, total)
	}
}
