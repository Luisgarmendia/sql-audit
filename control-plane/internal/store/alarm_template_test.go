package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestContainsAnyFilter(t *testing.T) {
	s := openAlarmStore(t)
	ctx := context.Background()
	at := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	for i, stmt := range []string{"CREATE LOGIN a", "alter LOGIN b", "create user c", "50% off_x", ""} {
		e := Event{ID: "e" + strconv.Itoa(i), OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: "ddl", Action: "A", Principal: "p", Success: true, Severity: "info", SessionID: "s",
			SequenceNo: uint64(i + 1), Raw: "{}"}
		if stmt != "" {
			e.Statement = &stmt
		}
		if err := s.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	const body = `{"statement":{"contains_any":["create login","ALTER login","0% off_"]}}`
	var f AlarmFilter
	if err := json.Unmarshal([]byte(body), &f); err != nil {
		t.Fatal(err)
	}
	rule, err := s.CreateRule(ctx, AlarmRule{Name: "r", Filter: f, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 60}, at)
	if err != nil {
		t.Fatal(err)
	}
	stored, err := s.GetRule(ctx, rule.ID)
	if err != nil {
		t.Fatal(err)
	}
	if got, _ := json.Marshal(stored.Filter); !strings.Contains(string(got), `"contains_any":["create login","ALTER login","0% off_"]`) {
		t.Errorf("round trip = %s", got)
	}
	// evaluation, preview and the incident events export share the matcher
	groups, err := s.CountGroups(ctx, stored, at.Add(-time.Minute), at.Add(time.Minute))
	if err != nil || len(groups) != 1 || groups[0].Count != 3 {
		t.Fatalf("groups = %+v, err %v, want one of 3", groups, err)
	}
	p, err := s.PreviewAlarmRule(ctx, stored, "1h", at.Add(time.Minute))
	if err != nil || p.Matched != 3 {
		t.Errorf("preview matched = %d, err %v, want 3", p.Matched, err)
	}
	evs, total, err := s.IncidentEvents(ctx, IncidentScope{Rule: stored, GroupKey: groups[0].Key,
		From: at.Add(-time.Minute), To: at.Add(time.Minute)}, 10, 0)
	var ids []string
	for _, e := range evs {
		ids = append(ids, e.ID)
	}
	slices.Sort(ids)
	if err != nil || total != 3 || !slices.Equal(ids, []string{"e0", "e1", "e3"}) {
		t.Errorf("incident events = %v total %d, err %v", ids, total, err)
	}
}

func TestContainsAnyValidation(t *testing.T) {
	tooMany := `["a"` + strings.Repeat(`,"a"`, 20) + `]`
	for name, c := range map[string]struct{ value, want string }{
		"empty list":  {`[]`, "contains_any needs at least one value"},
		"empty value": {`[""]`, "contains_any values must not be empty"},
		"too many":    {tooMany, "contains_any accepts at most 20 values"},
		"not a list":  {`"a"`, `operator "contains_any" must be an array of strings`},
		"null":        {`null`, `operator "contains_any" must be an array of strings`},
	} {
		t.Run(name, func(t *testing.T) {
			s := openAlarmStore(t)
			var f AlarmFilter
			if err := json.Unmarshal([]byte(`{"statement":{"contains_any":`+c.value+`}}`), &f); err != nil {
				t.Fatal(err)
			}
			_, err := s.CreateRule(context.Background(), AlarmRule{Name: "r", Filter: f,
				GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 60}, time.Now())
			if !errors.Is(err, ErrInvalidAlarmRule) || !strings.Contains(err.Error(), c.want) {
				t.Errorf("err = %v, want %q", err, c.want)
			}
			if rs, _ := s.ListRules(context.Background()); len(rs) != 0 {
				t.Errorf("rejected rule was stored: %+v", rs)
			}
		})
	}
}

func TestRuleTemplateID(t *testing.T) {
	s := openAlarmStore(t)
	ctx := context.Background()
	at := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	base := AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 60}
	// rules without a template are not limited
	for range 2 {
		if _, err := s.CreateRule(ctx, base, at); err != nil {
			t.Fatal(err)
		}
	}
	tpl := base
	tpl.TemplateID = "drop"
	created, err := s.CreateRule(ctx, tpl, at)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.CreateRule(ctx, tpl, at); !errors.Is(err, ErrTemplateActive) {
		t.Errorf("second activation err = %v, want ErrTemplateActive", err)
	}
	// an update that says nothing about the template keeps it
	edit := created
	edit.TemplateID, edit.Name = "", "edited"
	got, err := s.UpdateRule(ctx, edit)
	if err != nil || got.TemplateID != "drop" || got.Name != "edited" {
		t.Errorf("updated = %+v, err %v", got, err)
	}
	if rs, _ := s.ListRules(ctx); len(rs) != 3 {
		t.Errorf("rules = %d, want 3", len(rs))
	}
	if err := s.DeleteRule(ctx, created.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.CreateRule(ctx, tpl, at); err != nil {
		t.Errorf("activation after delete: %v", err)
	}
}

// Upgrading a database with rules adds the column without touching them.
func TestTemplateColumnMigrationKeepsRules(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "old.db")
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	ms, err := loadMigrations()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.ExecContext(ctx, `CREATE TABLE schema_migrations (
		version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
		t.Fatal(err)
	}
	for _, m := range ms {
		if m.version >= 28 || (m.name == ftsMigrationName && ftsProbe() != nil) {
			continue
		}
		if err := applyMigration(ctx, db, m); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := db.ExecContext(ctx, `INSERT INTO alarm_rules (id, name, filter, group_by, threshold, window_seconds,
		silence_minutes, notify_channel, notify_target, enabled, created_at) VALUES
		('old', 'mine', '{"action":"DROP_TABLE"}', '["principal"]', 3, 60, 7, 'log', '', 1, ?)`,
		time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC).Format(timeLayout)); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	rs, err := s.ListRules(ctx)
	if err != nil || len(rs) != 1 {
		t.Fatalf("rules = %+v, err %v", rs, err)
	}
	r := rs[0]
	if r.ID != "old" || r.Name != "mine" || r.Threshold != 3 || r.SilenceMinutes != 7 || r.Filter.Action != "DROP_TABLE" || r.TemplateID != "" {
		t.Errorf("rule changed by upgrade: %+v", r)
	}
}
