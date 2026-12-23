package store

import (
	"context"
	"database/sql"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func exConditions(pairs ...string) []ExclusionCondition {
	var out []ExclusionCondition
	for i := 0; i < len(pairs); i += 2 {
		out = append(out, ExclusionCondition{Field: pairs[i], Pattern: pairs[i+1]})
	}
	return out
}

func exInsert(t *testing.T, s *Store, n int, e Event) {
	t.Helper()
	e.ID, e.SequenceNo = fmt.Sprintf("ev-%d", n), uint64(n)
	e.OccurredAt, e.ReceivedAt = exNow.Add(-time.Minute), exNow
	e.Engine, e.Severity, e.SessionID, e.Success = "sqlserver", "info", "s", true
	if e.Category == "" {
		e.Category = "dml"
	}
	if e.Action == "" {
		e.Action = "SELECT"
	}
	if e.Raw == "" {
		e.Raw = "{}"
	}
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
}

// Every case is checked against the preview SQL and against the Go matcher
// behind the "excluded" badge.
func TestExclusionConditionsMatchOnlyWhenAllAreTrue(t *testing.T) {
	userDB := exConditions("principal", "svc*", "database", "sales")
	cases := []struct {
		name  string
		conds []ExclusionCondition
		event map[string]string // absent key: the event has no such value
		want  bool
	}{
		{"all true", userDB, map[string]string{"principal": "svc1", "database": "Sales"}, true},
		{"first false", userDB, map[string]string{"principal": "bob", "database": "sales"}, false},
		{"second false", userDB, map[string]string{"principal": "svc1", "database": "hr"}, false},
		{"second absent", userDB, map[string]string{"principal": "svc1"}, false},
		{"second blank", userDB, map[string]string{"principal": "svc1", "database": "  "}, false},
		{"all absent", userDB, nil, false},
		{"combined star on absent", exConditions("principal", "svc*", "database", "*"), map[string]string{"principal": "svc1"}, false},
		{"single star on absent keeps matching", exConditions("database", "*"), nil, true},
		{"single host star on absent", exConditions("host_name", "*"), nil, false},
		{"single host", exConditions("host_name", "ws?"), map[string]string{"host_name": "WS1"}, true},
		{"values are compared trimmed", exConditions("principal", "svc", "database", "sales"), map[string]string{"principal": " svc ", "database": "sales "}, true},
		{"same field twice", exConditions("principal", "svc*", "principal", "*bot"), map[string]string{"principal": "svc_bot"}, true},
		{"same field twice, one false", exConditions("principal", "svc*", "principal", "*bot"), map[string]string{"principal": "svc_app"}, false},
		{"bare object name", exConditions("object", "orders", "principal", "a"), map[string]string{"object": "dbo.orders", "principal": "a"}, true},
		{"action is never absent", exConditions("action", "SEL*", "principal", "a"), map[string]string{"principal": "a"}, true},
		{"seven fields", exConditions("principal", "p", "database", "d", "action", "SELECT", "object", "o", "client_host", "1.*", "application", "app", "host_name", "h"),
			map[string]string{"principal": "p", "database": "d", "object": "o", "client_host": "1.2", "application": "app", "host_name": "h"}, true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			s := exOpen(t)
			opt := func(k string) *string {
				if v, ok := tc.event[k]; ok {
					return &v
				}
				return nil
			}
			e := Event{InstanceID: "i1", Principal: tc.event["principal"], DatabaseName: opt("database"),
				ObjectName: opt("object"), ClientHost: opt("client_host"), ApplicationName: opt("application")}
			if h := opt("host_name"); h != nil {
				e.Raw = fmt.Sprintf(`{"host_name":%q}`, *h)
			}
			exInsert(t, s, 1, e)
			p, err := s.PreviewExclusion(context.Background(), ExclusionRule{Conditions: tc.conds}, "", "24h", exNow)
			if err != nil {
				t.Fatal(err)
			}
			if got := p.Matched == 1; got != tc.want {
				t.Errorf("preview excluded = %v, want %v", got, tc.want)
			}
			goMatch := true
			for _, c := range tc.conds {
				v := tc.event[c.Field]
				if c.Field == "action" {
					v = "SELECT"
				}
				goMatch = goMatch && exclusionConditionMatches(c, v, len(tc.conds) > 1)
			}
			if goMatch != tc.want {
				t.Errorf("matcher excluded = %v, want %v", goMatch, tc.want)
			}
		})
	}
}

// Twenty conditions, then enough of them to pass SQLite's expression depth
// limit: one false or absent value keeps the event.
func TestExclusionManyConditions(t *testing.T) {
	ctx := context.Background()
	for _, n := range []int{20, MaxExclusionParams} {
		t.Run(fmt.Sprint(n), func(t *testing.T) {
			s := exOpen(t)
			value := strings.Repeat("x", 3)
			for i := 0; i < n; i++ {
				value += fmt.Sprintf("-%d-", i)
			}
			var conds []ExclusionCondition
			for i := 0; i < n; i++ {
				conds = append(conds, ExclusionCondition{Field: "principal", Pattern: fmt.Sprintf("*-%d-*", i)})
			}
			last := fmt.Sprintf("-%d-", n-1)
			exInsert(t, s, 1, Event{InstanceID: "i1", Principal: value})
			exInsert(t, s, 2, Event{InstanceID: "i1", Principal: strings.Replace(value, last, "", 1)})
			exInsert(t, s, 3, Event{InstanceID: "i1"})
			r, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Conditions: conds, Enabled: true}, exNow)
			if err != nil {
				t.Fatal(err)
			}
			eff, err := s.EffectiveExclusions(ctx, "i1")
			if err != nil || len(eff) != 1 || len(eff[0].Conditions) != n || eff[0].Field != "" {
				t.Fatalf("effective = %d rules, %v", len(eff), err)
			}
			p, err := s.PreviewExclusion(ctx, ExclusionRule{Conditions: eff[0].Conditions}, "", "24h", exNow)
			if err != nil {
				t.Fatal(err)
			}
			if p.Matched != 1 || p.Total != 3 || len(p.Conditions) != n || p.Conditions[0].Matched != 2 || p.Conditions[n-1].Matched != 1 {
				t.Fatalf("preview matched=%d total=%d conditions=%d", p.Matched, p.Total, len(p.Conditions))
			}
			if !r.excludesValue("principal", value) || r.excludesValue("principal", strings.Replace(value, last, "", 1)) {
				t.Fatal("badge matcher disagrees with the preview")
			}
		})
	}
}

func TestExclusionChangesRecordWhoAndWhen(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	r, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "principal", Pattern: "a", Enabled: true, CreatedBy: "ana"}, exNow)
	if err != nil {
		t.Fatal(err)
	}
	note := "n"
	if _, err := s.UpdateExclusion(ctx, r.ID, ExclusionPatch{Note: &note, Actor: "bo"}, exNow.Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	got, err := s.GetExclusion(ctx, r.ID)
	if err != nil || got.CreatedBy != "ana" || got.UpdatedBy != "bo" {
		t.Fatalf("rule = %+v, %v", got, err)
	}
	if err := s.DeleteExclusion(ctx, r.ID, "cy", exNow.Add(2*time.Hour)); err != nil {
		t.Fatal(err)
	}
	var log string
	if err := s.db.QueryRow(`SELECT group_concat(action || ' ' || actor || ' ' || substr(at, 12, 2), ', ')
		FROM (SELECT * FROM exclusion_rule_changes WHERE rule_id = ? ORDER BY at)`, r.ID).Scan(&log); err != nil {
		t.Fatal(err)
	}
	if log != "create ana 12, update bo 13, delete cy 14" {
		t.Fatalf("changes = %q", log)
	}
}

func TestExclusionSuggestionsMachineNameAndCombinedBadge(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	db := "sales"
	exInsert(t, s, 1, Event{InstanceID: "i1", Principal: "svc", DatabaseName: &db, Raw: `{"host_name":"WS1"}`})
	exInsert(t, s, 2, Event{InstanceID: "i1", Principal: "svc", Raw: "not json \"host_name\""})
	for _, conds := range [][]ExclusionCondition{
		exConditions("principal", "svc", "database", "sales"),
		exConditions("host_name", "ws*"),
	} {
		if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Conditions: conds, Enabled: true}, exNow); err != nil {
			t.Fatal(err)
		}
	}
	sg, err := s.SuggestExclusions(ctx, "i1", "24h", exNow)
	if err != nil {
		t.Fatal(err)
	}
	// The combined rule does not hide everything of "svc" or "sales".
	if fmt.Sprint(sg.Fields["principal"], sg.Fields["database"], sg.Fields["host_name"]) != "[{svc 2 false}] [{sales 1 false}] [{WS1 1 true}]" {
		t.Fatalf("suggestions = %+v", sg.Fields)
	}
}

func TestMigration0036KeepsExistingRules(t *testing.T) {
	path := filepath.Join(t.TempDir(), "old.db")
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	exec := func(q string, args ...any) {
		t.Helper()
		if _, err := db.Exec(q, args...); err != nil {
			t.Fatal(err)
		}
	}
	exec(`CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`)
	ms, err := loadMigrations()
	if err != nil {
		t.Fatal(err)
	}
	const ts = "2026-01-02T03:04:05.000000000Z"
	for _, m := range ms {
		if m.version >= 36 {
			continue
		}
		body, err := os.ReadFile(filepath.Join("migrations", m.name))
		if err != nil {
			t.Fatal(err)
		}
		exec(string(body))
		exec(`INSERT INTO schema_migrations VALUES (?, ?, ?)`, m.version, m.name, ts)
	}
	exec(`INSERT INTO exclusion_rules VALUES ('r1','global',NULL,'principal','svc_*',1,'why',?,?)`, ts, ts)
	exec(`INSERT INTO audit_events (id, occurred_at, received_at, instance_id, engine, category, action,
		principal, success, severity, session_id, sequence_no, raw)
		VALUES ('old', ?, ?, 'i', 'sqlserver', 'dml', 'SELECT', 'sa', 1, 'info', 's', 1, '{"host_name":"WS7"}')`, ts, ts)
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	rs, err := s.ListExclusions(context.Background(), "")
	if err != nil || len(rs) != 1 || rs[0].Field != "principal" || rs[0].Pattern != "svc_*" || rs[0].Note != "why" ||
		!rs[0].Enabled || fmt.Sprint(rs[0].Conditions) != "[{principal svc_*}]" {
		t.Fatalf("rules = %+v, %v", rs, err)
	}
	var host string
	if err := s.db.QueryRow(`SELECT host_name FROM audit_events WHERE id = 'old'`).Scan(&host); err != nil || host != "WS7" {
		t.Fatalf("host_name = %q, %v", host, err)
	}
}
