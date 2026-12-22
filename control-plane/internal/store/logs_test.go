package store_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func seedLogs(t *testing.T, s *store.Store, instance string, timestamps ...int64) {
	t.Helper()
	entries := make([]store.AgentLog, 0, len(timestamps))
	for _, ts := range timestamps {
		entries = append(entries, store.AgentLog{
			TimestampUnixMs: ts, Level: "info", Target: "agent_core::client",
			Message: "line " + time.UnixMilli(ts).UTC().Format(time.RFC3339),
		})
	}
	if n, err := s.InsertAgentLogs(context.Background(), instance, entries, time.UnixMilli(timestamps[0])); err != nil || n != len(entries) {
		t.Fatalf("insert logs = %d, %v; want %d", n, err, len(entries))
	}
}

func logTimestamps(logs []store.AgentLog) []int64 {
	out := make([]int64, len(logs))
	for i, l := range logs {
		out[i] = l.TimestampUnixMs
	}
	return out
}

func TestQueryLogsNewestFirstWithFiltersAndCursor(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	seedLogs(t, s, "i1", 1000, 2000, 3000, 4000)
	seedLogs(t, s, "i2", 2500)
	if _, err := s.InsertAgentLogs(ctx, "i1", []store.AgentLog{
		{TimestampUnixMs: 3500, Level: "error", Target: "agent_core::sqlserver", Message: "boom"},
	}, time.UnixMilli(1)); err != nil {
		t.Fatal(err)
	}

	got, total, err := s.QueryLogs(ctx, store.LogFilter{InstanceID: "i1"})
	if err != nil {
		t.Fatal(err)
	}
	if total != 5 {
		t.Fatalf("total = %d, want 5", total)
	}
	if want := []int64{4000, 3500, 3000, 2000, 1000}; !slicesEqual(logTimestamps(got), want) {
		t.Fatalf("timestamps = %v, want %v", logTimestamps(got), want)
	}

	got, total, err = s.QueryLogs(ctx, store.LogFilter{InstanceID: "i1", Level: "ERROR"})
	if err != nil {
		t.Fatal(err)
	}
	if total != 1 || len(got) != 1 || got[0].Message != "boom" {
		t.Fatalf("level filter: %+v total %d", got, total)
	}

	first, total, err := s.QueryLogs(ctx, store.LogFilter{Limit: 2})
	if err != nil {
		t.Fatal(err)
	}
	if total != 6 || len(first) != 2 {
		t.Fatalf("first page = %d items, total %d; want 2/6", len(first), total)
	}
	second, total, err := s.QueryLogs(ctx, store.LogFilter{Before: first[len(first)-1].ID, Limit: 10})
	if err != nil {
		t.Fatal(err)
	}
	if total != 6 {
		t.Fatalf("second page total = %d, want 6", total)
	}
	for _, a := range first {
		for _, b := range second {
			if a.ID == b.ID {
				t.Fatalf("cursor repeated %s across pages", a.ID)
			}
		}
	}
	if want := []int64{3000, 2500, 2000, 1000}; !slicesEqual(logTimestamps(second), want) {
		t.Fatalf("second page = %v, want %v", logTimestamps(second), want)
	}

	if _, _, err := s.QueryLogs(ctx, store.LogFilter{Before: "nope"}); !errors.Is(err, store.ErrInvalidLogCursor) {
		t.Fatalf("bad cursor error = %v, want ErrInvalidLogCursor", err)
	}
}

func TestQueryLogsLimitDefaultsAndClamps(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	ts := make([]int64, 0, store.MaxLogLimit+10)
	for i := 0; i < store.MaxLogLimit+10; i++ {
		ts = append(ts, int64(i+1))
	}
	seedLogs(t, s, "i1", ts...)
	got, _, err := s.QueryLogs(ctx, store.LogFilter{})
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != store.DefaultLogLimit {
		t.Fatalf("default limit returned %d, want %d", len(got), store.DefaultLogLimit)
	}
	got, _, err = s.QueryLogs(ctx, store.LogFilter{Limit: 10_000})
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != store.MaxLogLimit {
		t.Fatalf("clamped limit returned %d, want %d", len(got), store.MaxLogLimit)
	}
}

func TestPruneAgentLogsByAgeAndPerInstanceCount(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	now := time.UnixMilli(100 * 24 * 60 * 60 * 1000)
	base := now.UnixMilli() - 10_000
	recent := func(n int64) int64 { return base + n }
	seedLogs(t, s, "i1", recent(1), recent(2), recent(3), recent(4), recent(5))
	seedLogs(t, s, "i2", recent(6), recent(7), recent(8))
	old := now.Add(-31 * 24 * time.Hour).UnixMilli()
	if _, err := s.InsertAgentLogs(ctx, "i1", []store.AgentLog{
		{TimestampUnixMs: old, Level: "info", Target: "t", Message: "old"},
	}, time.UnixMilli(old)); err != nil {
		t.Fatal(err)
	}

	deleted, err := s.PruneAgentLogs(ctx, now, store.LogRetention, 2)
	if err != nil {
		t.Fatal(err)
	}
	// 1 expired by age; i1 keeps 2 of its 5, i2 keeps 2 of its 3 -> 4 more.
	if deleted != 5 {
		t.Fatalf("deleted = %d, want 5", deleted)
	}
	for _, instance := range []string{"i1", "i2"} {
		got, total, err := s.QueryLogs(ctx, store.LogFilter{InstanceID: instance})
		if err != nil {
			t.Fatal(err)
		}
		if total != 2 || len(got) != 2 {
			t.Fatalf("%s kept %d logs (total %d), want 2", instance, len(got), total)
		}
	}
	if got, _, _ := s.QueryLogs(ctx, store.LogFilter{InstanceID: "i1"}); got[0].TimestampUnixMs != recent(5) {
		t.Fatalf("newest i1 log = %d, want %d", got[0].TimestampUnixMs, recent(5))
	}

	if n, err := s.PruneAgentLogs(ctx, now, 0, 0); err != nil || n != 0 {
		t.Fatalf("disabled prune = %d, %v; want 0", n, err)
	}
}

func slicesEqual(a, b []int64) bool {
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
