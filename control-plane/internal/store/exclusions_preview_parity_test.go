package store

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"testing"
	"time"
)

func previewOne(t *testing.T, s *Store, conds []ExclusionCondition) ExclusionPreview {
	t.Helper()
	p, err := s.PreviewExclusion(context.Background(), ExclusionRule{Conditions: conds}, "", "24h", exNow)
	if err != nil {
		t.Fatal(err)
	}
	return p
}

func warnCodes(p ExclusionPreview) string {
	var out []string
	for _, w := range p.Warnings {
		out = append(out, w.Code)
	}
	return fmt.Sprint(out)
}

func TestPreviewMatchesWhatTheAgentHides(t *testing.T) {
	s := exOpen(t)
	exInsert(t, s, 1, Event{InstanceID: "i1", Principal: "JOSÉ", Action: "LOGIN_FAILED", Category: "login",
		Raw: `{"action_id":"LGIF"}`})
	for _, c := range [][]ExclusionCondition{exConditions("action", "LGIF"), exConditions("principal", "josé")} {
		p := previewOne(t, s, c)
		if p.Matched != 1 || p.Conditions[0].Matched != 1 || warnCodes(p) != "[failed_logins]" {
			t.Errorf("%v: matched=%d warnings=%s", c, p.Matched, warnCodes(p))
		}
	}
}

// The agent compares a value and a pattern, both trimmed, under
// Latin1_General_CI_AS; an action also by its raw action_id. Each case is what
// that SQL answers, or, where it cannot be copied exactly, the wider answer.
func TestExclusionMatchingFollowsTheAgent(t *testing.T) {
	cases := []struct {
		field, pattern, value string
		actionID              string
		want                  bool
	}{
		{"action", "LG*", "LOGIN_FAILED", "LGIF", true},
		{"action", "lgif", "LOGIN_FAILED", "LGIF ", true},
		{"action", "LOGIN_*", "LOGIN_FAILED", "LGIF", true},
		{"action", "LGIS", "LOGIN_FAILED", "LGIF", false},
		{"action", "UNKNOWN", "UNKNOWN", "", true},
		{"principal", "josé", "JOSÉ", "", true},
		{"principal", "jose", "josé", "", false}, // accent sensitive
		{"principal", "josé", "jose\u0301", "", true},
		{"principal", "jos?", "JOSÉ", "", true},
		{"principal", "ñand*", "ÑANDÚ", "", true},
		{"principal", "ωmega", "ΩMEGA", "", true},
		{"principal", "abc", "ＡＢＣ", "", true}, // width insensitive
		{"principal", "かな", "カナ", "", true},   // kana insensitive
		{"principal", "strasse", "straße", "", true},
		{"principal", "a??b", "a😀b", "", true}, // no supplementary characters: two units
		{"principal", "a?b", "a😀b", "", true},
		{"principal", "svc", "s\u00advc", "", true},
		{"principal", "  svc  ", " svc ", "", true},
		{"principal", "svc", "svc x", "", false},
		{"principal", "a[*]b", "a*b", "", true},
		{"principal", "a[*]b", "axb", "", false},
		{"principal", `DOM\*`, `dom\x`, "", true},
		{"principal", "100%_", "100%_", "", true},
		{"principal", "100%_", "100xx", "", false},
		{"principal", "*", "", "", true},
		{"principal", "?", "", "", false},
		{"host_name", "*", "", "", false},
		{"object", "tabla_ñ", "dbo.TABLA_Ñ", "", true},
	}
	for _, tc := range cases {
		t.Run(fmt.Sprintf("%s %q %q", tc.field, tc.pattern, tc.value), func(t *testing.T) {
			s := exOpen(t)
			e := Event{InstanceID: "i1", Raw: fmt.Sprintf(`{"action_id":%q,"host_name":%q}`, tc.actionID, "")}
			switch tc.field {
			case "principal":
				e.Principal = tc.value
			case "action":
				e.Action = tc.value
			case "object":
				e.ObjectName = &tc.value
			}
			exInsert(t, s, 1, e)
			c := ExclusionCondition{tc.field, tc.pattern}
			p := previewOne(t, s, []ExclusionCondition{c})
			if got := p.Matched == 1; got != tc.want {
				t.Errorf("preview = %v, want %v", got, tc.want)
			}
			// The "excluded" badge sees only the stored value, not raw.
			if tc.actionID == "" {
				if got := (ExclusionRule{Field: tc.field, Pattern: tc.pattern}).excludesValue(tc.field, tc.value); got != tc.want {
					t.Errorf("badge = %v, want %v", got, tc.want)
				}
			}
		})
	}
}

func TestExclusionPatternOfOnlySpacesIsRejected(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	r, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "principal", Pattern: "a", Enabled: true}, exNow)
	if err != nil {
		t.Fatal(err)
	}
	blank := "   "
	_, createErr := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "principal", Pattern: blank}, exNow)
	_, patchErr := s.UpdateExclusion(ctx, r.ID, ExclusionPatch{Pattern: &blank}, exNow)
	_, previewErr := s.PreviewExclusion(ctx, ExclusionRule{Field: "database", Pattern: blank}, "", "24h", exNow)
	for _, err := range []error{createErr, patchErr, previewErr} {
		if !errors.Is(err, ErrInvalidExclusion) {
			t.Errorf("err = %v, want invalid", err)
		}
	}
	if all, _ := s.ListExclusions(ctx, ""); len(all) != 1 || all[0].Pattern != "a" {
		t.Fatalf("rules = %+v", all)
	}
}

// Enabling or disabling a rule while it is being narrowed must not restore the
// broader conditions.
func TestExclusionConcurrentUpdatesKeepBothChanges(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	for i := 0; i < 300; i++ {
		r, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "principal", Pattern: "*"}, exNow)
		if err != nil {
			t.Fatal(err)
		}
		on := true
		narrow := exConditions("principal", "svc", "database", "tmp")
		var wg sync.WaitGroup
		for _, p := range []ExclusionPatch{{Enabled: &on}, {Conditions: &narrow}} {
			wg.Add(1)
			go func() {
				defer wg.Done()
				if _, err := s.UpdateExclusion(ctx, r.ID, p, exNow); err != nil {
					t.Error(err)
				}
			}()
		}
		wg.Wait()
		got, err := s.GetExclusion(ctx, r.ID)
		if err != nil || !got.Enabled || len(got.Conditions) != 2 {
			t.Fatalf("try %d: enabled=%v conditions=%v err=%v", i, got.Enabled, got.Conditions, err)
		}
		if err := s.DeleteExclusion(ctx, r.ID, "t", exNow); err != nil {
			t.Fatal(err)
		}
	}
}

func TestExclusionPreviewIsBoundedInTime(t *testing.T) {
	s := exOpen(t)
	if _, err := s.db.Exec(`WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 20000)
		INSERT INTO audit_events (id, occurred_at, received_at, instance_id, engine, category, action, principal, success, severity, session_id, sequence_no, raw)
		SELECT 'e'||i, ?, ?, 'i1', 'sqlserver', 'dml', 'SELECT', 'u'||i, 1, 'info', 's', i, '{}' FROM n`,
		exNow.Format(timeLayout), exNow.Format(timeLayout)); err != nil {
		t.Fatal(err)
	}
	var conds []ExclusionCondition
	for i := 0; i < MaxExclusionParams; i++ {
		conds = append(conds, ExclusionCondition{"principal", fmt.Sprintf("*u*%d*", i)})
	}
	defer func(d time.Duration) { exclusionPreviewTimeout = d }(exclusionPreviewTimeout)
	exclusionPreviewTimeout = 200 * time.Millisecond
	start := time.Now()
	_, err := s.PreviewExclusion(context.Background(), ExclusionRule{Conditions: conds}, "", "24h", exNow)
	if !errors.Is(err, ErrExclusionPreviewTooSlow) || time.Since(start) > 5*time.Second {
		t.Fatalf("err = %v after %s", err, time.Since(start))
	}
}

// The "excluded" badge of an action uses the raw action_id too.
func TestExclusionBadgeMatchesTheRawActionID(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exInsert(t, s, 1, Event{InstanceID: "i1", Action: "LOGIN_FAILED", Raw: `{"action_id":"LGIF"}`})
	exInsert(t, s, 2, Event{InstanceID: "i1", Action: "SELECT", Raw: `{"action_id":"SL"}`})
	if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "action", Pattern: "lgif", Enabled: true}, exNow); err != nil {
		t.Fatal(err)
	}
	sg, err := s.SuggestExclusions(ctx, "", "24h", exNow)
	if err != nil {
		t.Fatal(err)
	}
	if got := fmt.Sprint(sg.Fields["action"]); got != "[{LOGIN_FAILED 1 true} {SELECT 1 false}]" {
		t.Fatalf("action suggestions = %s", got)
	}
}
