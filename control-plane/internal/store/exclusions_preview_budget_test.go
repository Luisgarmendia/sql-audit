package store

import (
	"context"
	"errors"
	"fmt"
	"reflect"
	"testing"
	"time"
)

// Events stored without raw action_id are matched by the id their action name
// stands for, when only one does.
func TestExclusionActionIDIsDerivedFromTheName(t *testing.T) {
	cases := []struct {
		pattern, action string
		want            bool
	}{
		{"LGIF", "LOGIN_FAILED", true},
		{"CR", "CREATE_TABLE", true},
		{"DR", "DROP_MEMBER", false}, // DPRL, not DROP
		{"DPRL", "DROP_MEMBER", true},
		{"G", "GRANT", false}, // G or GWG
	}
	for _, tc := range cases {
		s := exOpen(t)
		exInsert(t, s, 1, Event{InstanceID: "i1", Action: tc.action})
		p := previewOne(t, s, exConditions("action", tc.pattern))
		if (p.Matched == 1) != tc.want {
			t.Errorf("%s on %s: matched=%d, want %v", tc.pattern, tc.action, p.Matched, tc.want)
		}
		badge := (ExclusionRule{Field: "action", Pattern: tc.pattern}).excludesValue("action", tc.action)
		if badge != tc.want {
			t.Errorf("%s on %s: badge=%v, want %v", tc.pattern, tc.action, badge, tc.want)
		}
	}
}

// previewSettings shrinks the chunk and budget for one test.
func previewSettings(t *testing.T, chunk int, budget time.Duration) {
	t.Helper()
	c, b := exclusionFirstChunk, exclusionPreviewBudget
	t.Cleanup(func() { exclusionFirstChunk, exclusionPreviewBudget = c, b })
	exclusionFirstChunk, exclusionPreviewBudget = chunk, budget
}

// exSeedMixed inserts 60 events, one a minute, newest first by number.
func exSeedMixed(t *testing.T, s *Store) {
	t.Helper()
	for i := 1; i <= 60; i++ {
		db := fmt.Sprintf("db%d", i%3)
		e := Event{ID: fmt.Sprintf("ev-%d", i), SequenceNo: uint64(i), OccurredAt: exNow.Add(-time.Duration(i) * time.Minute),
			ReceivedAt: exNow, InstanceID: fmt.Sprintf("i%d", i%2), Engine: "sqlserver", Category: "dml", Action: "SELECT",
			Principal: fmt.Sprintf("u%d", i%4), DatabaseName: &db, Success: true, Severity: "info", SessionID: "s", Raw: `{"action_id":"SL"}`}
		switch {
		case i%7 == 0:
			e.Action, e.Category, e.Success, e.Raw = "LOGIN_FAILED", "login", false, `{"action_id":"LGIF"}`
		case i%11 == 0:
			e.Action, e.Category, e.Raw = "GRANT", "permission", `{"action_id":"G"}`
		}
		if err := s.Insert(context.Background(), e); err != nil {
			t.Fatal(err)
		}
	}
}

func TestExclusionPreviewInChunksCountsTheSame(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exSeedMixed(t, s)
	r := AlarmRule{Name: "failed", Filter: AlarmFilter{Action: "LOGIN_FAILED"}, Enabled: true, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 60, NotifyChannel: "webhook", NotifyTarget: "https://example.com/hook"}
	if _, err := s.CreateRule(ctx, r, exNow); err != nil {
		t.Fatal(err)
	}
	for _, conds := range [][]ExclusionCondition{
		exConditions("principal", "u1"),
		exConditions("action", "LG*"),
		exConditions("principal", "u*", "database", "db1", "action", "*"),
		exConditions("principal", "u1", "principal", "*1", "action", "SL"),
	} {
		for _, inst := range []string{"", "i1"} {
			previewSettings(t, 2000, time.Minute)
			whole, err := s.PreviewExclusion(ctx, ExclusionRule{Conditions: conds}, inst, "24h", exNow)
			if err != nil {
				t.Fatal(err)
			}
			// Chunks never go under the first size, so this reads in many steps.
			previewSettings(t, 3, time.Minute)
			parts, err := s.PreviewExclusion(ctx, ExclusionRule{Conditions: conds}, inst, "24h", exNow)
			if err != nil {
				t.Fatal(err)
			}
			if whole.Partial || parts.Partial || whole.Matched == 0 || !reflect.DeepEqual(whole, parts) {
				t.Errorf("%v %q:\nwhole %+v\nparts %+v", conds, inst, whole, parts)
			}
		}
	}
}

func TestExclusionPreviewOutOfBudgetAnswersWithTheNewestEvents(t *testing.T) {
	s := exOpen(t)
	exSeedMixed(t, s)
	previewSettings(t, 14, 0)
	p, err := s.PreviewExclusion(context.Background(), ExclusionRule{Field: "action", Pattern: "LGIF"}, "", "24h", exNow)
	if err != nil {
		t.Fatal(err)
	}
	if !p.Partial || !p.CoveredFrom.Equal(exNow.Add(-14*time.Minute)) || p.Total != 14 || p.Matched != 2 ||
		p.Conditions[0].Matched != 2 || len(p.Events) != 2 || warnCodes(p) != "[failed_logins]" {
		t.Fatalf("preview = %+v", p)
	}
}

func TestExclusionPreviewStopsWhenTheCallerLeaves(t *testing.T) {
	s := exOpen(t)
	exSeedMixed(t, s)
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := s.PreviewExclusion(ctx, ExclusionRule{Field: "principal", Pattern: "u1"}, "", "24h", exNow); !errors.Is(err, context.Canceled) {
		t.Fatalf("err = %v", err)
	}
}
