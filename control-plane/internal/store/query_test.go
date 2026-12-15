package store_test

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func filterEvent(id, instance string, db *string, category, action string, seq uint64) store.Event {
	return store.Event{
		ID:           id,
		OccurredAt:   time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC).Add(time.Duration(seq) * time.Second),
		ReceivedAt:   time.Date(2026, 2, 1, 10, 5, 0, 0, time.UTC),
		InstanceID:   instance,
		DatabaseName: db,
		Engine:       "sql_server",
		Category:     category,
		Action:       action,
		Principal:    "alice",
		ClientHost:   strPtr("10.0.0.5"),
		Success:      true,
		Severity:     "info",
		SessionID:    "sess",
		SequenceNo:   seq,
		Raw:          `{}`,
	}
}

func seedFilterEvents(t *testing.T) *store.Store {
	t.Helper()
	s, _ := openTemp(t)
	ctx := context.Background()
	events := []store.Event{
		filterEvent("e3", "i1", nil, "login", "LOGIN_SUCCESS", 3),
		filterEvent("e1", "i1", strPtr("db1"), "login", "LOGIN_FAILED", 1),
		filterEvent("e5", "i2", strPtr("db1"), "admin", "ADD_LOGIN", 5),
		filterEvent("e2", "i1", strPtr("db2"), "ddl", "CREATE_TABLE", 2),
		filterEvent("e4", "i2", strPtr("db1"), "login", "LOGIN_FAILED", 4),
	}
	for _, e := range events {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	return s
}

func idsOf(events []store.Event) []string {
	ids := make([]string, len(events))
	for i, e := range events {
		ids[i] = e.ID
	}
	return ids
}

func equalStrings(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

func TestQueryEventsFiltersAndOrdering(t *testing.T) {
	s := seedFilterEvents(t)
	ctx := context.Background()
	tests := []struct {
		name   string
		filter store.EventFilter
		want   []string
	}{
		{"no filters newest first", store.EventFilter{}, []string{"e5", "e4", "e3", "e2", "e1"}},
		{"instance", store.EventFilter{InstanceID: "i1"}, []string{"e3", "e2", "e1"}},
		{"database", store.EventFilter{DatabaseName: "db1"}, []string{"e5", "e4", "e1"}},
		{"category", store.EventFilter{Category: "login"}, []string{"e4", "e3", "e1"}},
		{"action", store.EventFilter{Action: "LOGIN_FAILED"}, []string{"e4", "e1"}},
		{"instance+database", store.EventFilter{InstanceID: "i2", DatabaseName: "db1"}, []string{"e5", "e4"}},
		{"instance+database+category", store.EventFilter{InstanceID: "i2", DatabaseName: "db1", Category: "login"}, []string{"e4"}},
		{"category+action", store.EventFilter{Category: "login", Action: "LOGIN_FAILED"}, []string{"e4", "e1"}},
		{"unknown instance", store.EventFilter{InstanceID: "nope"}, nil},
		{"unknown category", store.EventFilter{Category: "nope"}, nil},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			evs, err := s.QueryEvents(ctx, tt.filter)
			if err != nil {
				t.Fatalf("query: %v", err)
			}
			got := idsOf(evs)
			if len(got) != len(tt.want) || !equalStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
		})
	}
}

func TestQueryEventsLimitDefaultAndMax(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	total := store.MaxEventLimit + 5
	for i := 1; i <= total; i++ {
		e := filterEvent(fmt.Sprintf("e%04d", i), "i1", strPtr("db1"), "login", "LOGIN_FAILED", uint64(i))
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %d: %v", i, err)
		}
	}
	newest := fmt.Sprintf("e%04d", total)

	t.Run("default limit", func(t *testing.T) {
		evs, err := s.QueryEvents(ctx, store.EventFilter{})
		if err != nil {
			t.Fatal(err)
		}
		if len(evs) != store.DefaultEventLimit {
			t.Fatalf("got %d events, want default %d", len(evs), store.DefaultEventLimit)
		}
		if evs[0].ID != newest {
			t.Fatalf("newest first: got %s, want %s", evs[0].ID, newest)
		}
		oldestWanted := fmt.Sprintf("e%04d", total-store.DefaultEventLimit+1)
		if evs[len(evs)-1].ID != oldestWanted {
			t.Fatalf("oldest kept: got %s, want %s", evs[len(evs)-1].ID, oldestWanted)
		}
	})

	t.Run("explicit limit", func(t *testing.T) {
		evs, err := s.QueryEvents(ctx, store.EventFilter{Limit: 3})
		if err != nil {
			t.Fatal(err)
		}
		want := []string{newest, fmt.Sprintf("e%04d", total-1), fmt.Sprintf("e%04d", total-2)}
		if got := idsOf(evs); !equalStrings(got, want) {
			t.Fatalf("got %v, want %v", got, want)
		}
	})

	t.Run("limit clamped to max", func(t *testing.T) {
		evs, err := s.QueryEvents(ctx, store.EventFilter{Limit: store.MaxEventLimit + 100})
		if err != nil {
			t.Fatal(err)
		}
		if len(evs) != store.MaxEventLimit {
			t.Fatalf("got %d events, want max %d", len(evs), store.MaxEventLimit)
		}
		if evs[0].ID != newest {
			t.Fatalf("newest first: got %s, want %s", evs[0].ID, newest)
		}
	})
}

func TestListInstancesWithEventCounts(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	t0 := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	for _, a := range []struct{ agent, instance string }{{"ag-a", "inst-a"}, {"ag-b", "inst-b"}, {"ag-empty", "inst-empty"}} {
		if err := s.UpsertAgent(ctx, a.agent, a.instance, "1.0.0", t0); err != nil {
			t.Fatalf("upsert %s: %v", a.agent, err)
		}
	}
	for _, e := range []store.Event{
		filterEvent("a1", "inst-a", strPtr("db1"), "login", "LOGIN_FAILED", 1),
		filterEvent("a2", "inst-a", strPtr("db1"), "ddl", "CREATE_TABLE", 2),
		filterEvent("b1", "inst-b", nil, "admin", "ADD_LOGIN", 1),
		filterEvent("g1", "inst-ghost", strPtr("db1"), "login", "LOGIN_FAILED", 1),
	} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	got, err := s.ListInstances(ctx)
	if err != nil {
		t.Fatalf("list instances: %v", err)
	}
	want := []store.Instance{
		{ID: "inst-a", Name: "inst-a", Engine: "unknown", Host: "", EventCount: 2},
		{ID: "inst-b", Name: "inst-b", Engine: "unknown", Host: "", EventCount: 1},
		{ID: "inst-empty", Name: "inst-empty", Engine: "unknown", Host: "", EventCount: 0},
	}
	if len(got) != len(want) {
		t.Fatalf("got %+v, want %+v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("row %d: got %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestListDatabases(t *testing.T) {
	s := seedFilterEvents(t)
	got, err := s.ListDatabases(context.Background())
	if err != nil {
		t.Fatalf("list databases: %v", err)
	}
	want := []store.Database{
		{InstanceID: "i1", DatabaseName: "db1", EventCount: 1},
		{InstanceID: "i1", DatabaseName: "db2", EventCount: 1},
		{InstanceID: "i2", DatabaseName: "db1", EventCount: 2},
	}
	if len(got) != len(want) {
		t.Fatalf("got %+v, want %+v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("row %d: got %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestListAgents(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	t0 := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	t1 := t0.Add(time.Minute)
	if err := s.UpsertAgent(ctx, "ag-b", "inst-b", "1.2.3", t0); err != nil {
		t.Fatal(err)
	}
	if err := s.UpsertAgent(ctx, "ag-a", "inst-a", "1.0.0", t1); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgents(ctx)
	if err != nil {
		t.Fatalf("list agents: %v", err)
	}
	want := []store.Agent{
		{ID: "ag-a", InstanceID: "inst-a", Version: "1.0.0", Status: store.AgentStatusOnline, LastSeenAt: t1},
		{ID: "ag-b", InstanceID: "inst-b", Version: "1.2.3", Status: store.AgentStatusOnline, LastSeenAt: t0},
	}
	if len(got) != len(want) {
		t.Fatalf("got %+v, want %+v", got, want)
	}
	for i := range want {
		if got[i].ID != want[i].ID || got[i].InstanceID != want[i].InstanceID ||
			got[i].Version != want[i].Version || got[i].Status != want[i].Status ||
			!got[i].LastSeenAt.Equal(want[i].LastSeenAt) {
			t.Fatalf("row %d: got %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestEventStats(t *testing.T) {
	s := seedFilterEvents(t)
	total, byCategory, err := s.EventStats(context.Background())
	if err != nil {
		t.Fatalf("event stats: %v", err)
	}
	if total != 5 {
		t.Fatalf("total = %d, want 5", total)
	}
	want := map[string]int64{"login": 3, "ddl": 1, "admin": 1}
	if len(byCategory) != len(want) {
		t.Fatalf("by category = %v, want %v", byCategory, want)
	}
	for k, v := range want {
		if byCategory[k] != v {
			t.Fatalf("by category = %v, want %v", byCategory, want)
		}
	}
}
