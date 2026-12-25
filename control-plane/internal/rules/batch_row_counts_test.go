package rules

import (
	"context"
	"encoding/json"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestConfigAndLinkedIgnoreBatchText(t *testing.T) {
	at := now.Add(-time.Minute)
	batch := func(id, stmt string, seq uint64) store.Event {
		return store.Event{
			ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: "admin", Action: "BATCH_COMPLETED", Principal: "alice", Success: true,
			Severity: "info", SessionID: "s", SequenceNo: seq, Statement: &stmt,
			Raw: `{"affected_rows":1,"response_rows":1,"duration_milliseconds":5}`,
		}
	}
	for _, c := range []struct {
		name, template, statement string
	}{
		{"config", "config", "EXEC sp_configure 'show advanced options', 1"},
		{"linked", "linked", "EXEC sp_addlinkedserver @server = N'x'"},
	} {
		t.Run(c.name, func(t *testing.T) {
			f := newFixture(t)
			f.activate(c.template, TemplateInputs{})
			if err := f.s.Insert(context.Background(), batch("b1", c.statement, 1)); err != nil {
				t.Fatal(err)
			}
			rec := &recorder{}
			f.tick(rec, now)
			if rec.count() != 0 {
				t.Errorf("batch text raised %d %s incidents", rec.count(), c.template)
			}
			if incs, _ := f.s.ListIncidents(context.Background(), ""); len(incs) != 0 {
				t.Errorf("incidents = %+v", incs)
			}
			// the matching real event still fires
			var action, category string
			if c.template == "config" {
				action, category = "ALTER_SETTINGS", "admin"
			} else {
				action, category = "CREATE_OBJECT", "ddl"
			}
			stmt := "EXEC sp_configure 'show advanced options', 1"
			if c.template == "linked" {
				stmt = "EXEC sp_addlinkedserver @server = N'x'"
			}
			if err := f.s.Insert(context.Background(), store.Event{ID: "real1", OccurredAt: at, ReceivedAt: at,
				InstanceID: "i1", Engine: "sql_server", Category: category, Action: action, Principal: "alice",
				Success: true, Severity: "info", SessionID: "s", SequenceNo: 10, Raw: "{}", Statement: &stmt}); err != nil {
				t.Fatal(err)
			}
			f.tick(rec, now)
			if rec.count() != 1 {
				t.Errorf("real %s event notifications = %d, want 1", c.template, rec.count())
			}
		})
	}
	t.Run("custom rule does not alert on batch text alone", func(t *testing.T) {
		f := newFixture(t)
		if _, err := f.s.CreateRule(context.Background(), store.AlarmRule{Name: "custom",
			Filter: store.AlarmFilter{Category: "admin"}, GroupBy: []string{"principal"}, Threshold: 1,
			WindowSeconds: 600, NotifyChannel: "log", Enabled: true}, now); err != nil {
			t.Fatal(err)
		}
		stmt := "EXEC sp_configure 'show advanced options', 1"
		if err := f.s.Insert(context.Background(), batch("b1", stmt, 1)); err != nil {
			t.Fatal(err)
		}
		rec := &recorder{}
		f.tick(rec, now)
		if rec.count() != 0 {
			t.Errorf("custom rule alerted on batch text alone: %d", rec.count())
		}
	})
}

func TestMassreadCountsSplitBatchOnceAndShowsAccessEvents(t *testing.T) {
	limit := 10000
	at := now.Add(-time.Minute)
	batchRaw := func(group string, n int) string {
		return fmt.Sprintf(`{"connection_id":"c1","file_name":"F1","audit_file_offset":%d,"sequence_number":%d,`+
			`"sequence_group_id":%q,"affected_rows":20000,"response_rows":20000,"duration_milliseconds":1000}`,
			200+n, n, group)
	}
	accessRaw := func(offset int) string {
		return fmt.Sprintf(`{"connection_id":"c1","file_name":"F1","audit_file_offset":%d,"sequence_number":1}`, offset)
	}
	insert := func(f *fixture, id, category, action, object string, raw string, seq uint64, when time.Time) {
		f.t.Helper()
		e := store.Event{
			ID: id, OccurredAt: when, ReceivedAt: when, InstanceID: "i1",
			DatabaseName: strPtr("App"), Engine: "sql_server", Category: category, Action: action,
			Principal: "alice", Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: raw,
		}
		if object != "" {
			e.ObjectName = strPtr(object)
		}
		if err := f.s.Insert(context.Background(), e); err != nil {
			t.Fatal(err)
		}
	}
	seedBatch := func(f *fixture) {
		insert(f, "a1", "dml", "SELECT", "dbo.A", accessRaw(100), 1, at.Add(-500*time.Millisecond))
		insert(f, "a2", "dml", "SELECT", "dbo.B", accessRaw(110), 2, at.Add(-400*time.Millisecond))
		insert(f, "b1", "admin", "BATCH_COMPLETED", "App", batchRaw("g1", 1), 3, at)
		insert(f, "b2", "admin", "BATCH_COMPLETED", "App", batchRaw("g1", 2), 4, at)
	}

	t.Run("split batch counts once for the threshold", func(t *testing.T) {
		f := newFixture(t)
		f.activate("massread", TemplateInputs{RowsOver: &limit, Threshold: intPtr(2)})
		seedBatch(f)
		rec := &recorder{}
		f.tick(rec, now)
		if rec.count() != 0 {
			t.Errorf("split batch counted as two events: %d notifications", rec.count())
		}
	})

	t.Run("incident lists linked access events and event count agrees", func(t *testing.T) {
		f := newFixture(t)
		r := f.activate("massread", TemplateInputs{RowsOver: &limit})
		seedBatch(f)
		rec := &recorder{}
		f.tick(rec, now)
		incs := f.incidents(r)
		if len(incs) != 1 {
			t.Fatalf("incidents = %+v", incs)
		}
		inc := incs[0]
		from, to := store.IncidentRange(inc, r, now)
		ctx := context.Background()
		evs, total, err := f.s.IncidentEvents(ctx, store.IncidentScope{
			Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey, From: from, To: to,
		}, 100, 0)
		if err != nil {
			t.Fatal(err)
		}
		ids := map[string]bool{}
		for _, e := range evs {
			ids[e.ID] = true
			if e.Action == "BATCH_COMPLETED" {
				t.Errorf("batch row listed in incident events: %+v", e)
			}
		}
		if total != 2 || len(evs) != 2 || !ids["a1"] || !ids["a2"] {
			t.Errorf("incident events = %v total %d, want a1 and a2", ids, total)
		}
		if inc.EventCount != total {
			t.Errorf("incident event_count = %d, related events total = %d", inc.EventCount, total)
		}
		if rec.count() != 1 || rec.ns[0].EventCount != total {
			t.Errorf("notification count = %d event_count = %d, want %d", rec.count(), rec.ns[0].EventCount, total)
		}
		b, err := f.s.IncidentBreakdown(ctx, store.IncidentScope{
			Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey, From: from, To: to,
		})
		if err != nil {
			t.Fatal(err)
		}
		if b.Total != total {
			t.Errorf("breakdown total = %d, want %d", b.Total, total)
		}
	})

	t.Run("rows_over uses real batch counts", func(t *testing.T) {
		f := newFixture(t)
		f.activate("massread", TemplateInputs{RowsOver: intPtr(30000)})
		seedBatch(f)
		rec := &recorder{}
		f.tick(rec, now)
		if rec.count() != 0 {
			t.Errorf("20000 rows over threshold 30000 fired")
		}
	})
}

func strPtr(s string) *string { return &s }
func intPtr(n int) *int       { return &n }

// silence unused import when json used in future cases
var _ = json.Marshal
