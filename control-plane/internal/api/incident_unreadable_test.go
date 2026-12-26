package api_test

import (
	"context"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// An incident of a rule that watches a sensitive action includes the events
// whose action could not be read, as the engine counted them.
func TestIncidentUnreadableRecordEvents(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{
		Name: "successful logins", Filter: store.AlarmFilter{Action: "LOGIN_SUCCEEDED"},
		GroupBy: []string{"principal"}, Threshold: 2, WindowSeconds: 600,
		NotifyChannel: "log", Enabled: true,
	}, triageT0.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	key, err := store.GroupKey(rule.GroupBy, []string{"sa"})
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, key, 2, triageT0, triageT0.Add(time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if err := st.ResolveIncident(ctx, inc.ID, triageT0.Add(5*time.Minute)); err != nil {
		t.Fatal(err)
	}
	seq := uint64(0)
	insert := func(id string, at time.Time, action string, success bool) {
		seq++
		e := store.Event{
			ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: "login", Action: action, Principal: "sa", Success: success,
			Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
		}
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", id, err)
		}
	}
	readable := "readable"
	unread := "unread"
	insert(readable, triageT0.Add(time.Minute), "LOGIN_SUCCEEDED", true)
	insert(unread, triageT0.Add(2*time.Minute), "UNREADABLE_RECORD", true)

	page := decode[pageJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID+"/events", ""))
	if page.Total != 2 || len(page.Items) != 2 || page.Items[0].ID != unread || page.Items[1].ID != readable {
		t.Fatalf("events = %v total %d, want [%s %s]", page.ids(), page.Total, unread, readable)
	}
	detail := decode[incidentDetailJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID, ""))
	if detail.DistinctStatements != 2 {
		t.Fatalf("distinct_statements = %d, want 2", detail.DistinctStatements)
	}
	b := decode[breakdownJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID+"/breakdown", ""))
	if b.Total != 2 || b.DistinctStatements != 2 {
		t.Fatalf("breakdown total %d distinct %d, want 2 and 2", b.Total, b.DistinctStatements)
	}
	actions := map[string]int{}
	for _, a := range b.Tops["actions"] {
		actions[a.Value] = a.Count
	}
	if actions["LOGIN_SUCCEEDED"] != 1 || actions["UNREADABLE_RECORD"] != 1 || len(actions) != 2 {
		t.Fatalf("breakdown actions = %v", b.Tops["actions"])
	}
}
