package store_test

import (
	"context"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestQueryLogsSearch(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	insert := func(instance string, entries ...store.AgentLog) {
		t.Helper()
		if _, err := s.InsertAgentLogs(ctx, instance, entries, time.UnixMilli(1)); err != nil {
			t.Fatal(err)
		}
	}
	line := func(ts int64, level, target, message string) store.AgentLog {
		return store.AgentLog{TimestampUnixMs: ts, Level: level, Target: target, Message: message}
	}
	insert("i1",
		line(1000, "info", "agent_core::client", "Connected to plane"),
		line(2000, "error", "agent_core::sqlserver", "usage 100% of disk"),
		line(3000, "info", "agent_core::buffer", `path C:\data\x`),
		line(4000, "info", "agent_core::buffer", "usage 1000 of disk"),
		line(5000, "error", "agent_core::client", "CONEXIÓN perdida"),
	)
	insert("i2", line(2500, "info", "agent_core::client", "connected again"))

	cases := []struct {
		name   string
		filter store.LogFilter
		want   []int64
	}{
		{"message ignores case", store.LogFilter{Search: "CONNECTED"}, []int64{2500, 1000}},
		{"target", store.LogFilter{Search: "SQLServer"}, []int64{2000}},
		{"non ascii case", store.LogFilter{Search: "conexión"}, []int64{5000}},
		{"percent is literal", store.LogFilter{Search: "100%"}, []int64{2000}},
		{"lone percent", store.LogFilter{Search: "%"}, []int64{2000}},
		{"underscore is literal", store.LogFilter{Search: "t_p"}, nil},
		{"backslash is literal", store.LogFilter{Search: `c:\data\`}, []int64{3000}},
		{"with instance", store.LogFilter{Search: "connected", InstanceID: "i1"}, []int64{1000}},
		{"with level", store.LogFilter{Search: "agent_core::client", Level: "error"}, []int64{5000}},
		{"no match", store.LogFilter{Search: "nothing here"}, nil},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			got, total, err := s.QueryLogs(ctx, c.filter)
			if err != nil {
				t.Fatal(err)
			}
			if !slicesEqual(logTimestamps(got), c.want) || total != len(c.want) {
				t.Fatalf("timestamps = %v total %d, want %v", logTimestamps(got), total, c.want)
			}
		})
	}

	t.Run("cursor pages the matches only", func(t *testing.T) {
		f := store.LogFilter{Search: "agent_core::client", Limit: 1}
		var seen []int64
		for range 5 {
			got, total, err := s.QueryLogs(ctx, f)
			if err != nil {
				t.Fatal(err)
			}
			if total != 3 {
				t.Fatalf("total = %d, want 3", total)
			}
			if len(got) == 0 {
				break
			}
			seen = append(seen, logTimestamps(got)...)
			f.Before = got[len(got)-1].ID
		}
		if want := []int64{5000, 2500, 1000}; !slicesEqual(seen, want) {
			t.Fatalf("paged = %v, want %v", seen, want)
		}
	})
}
