package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"testing"
	"time"
)

func openAlarmStore(t *testing.T) *Store {
	t.Helper()
	s, err := Open(filepath.Join(t.TempDir(), "alarms.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s
}

func TestAlarmRuleCRUD(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	in := AlarmRule{
		Name:          "failed logins",
		Filter:        AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy:       []string{"principal", "instance_id"},
		Threshold:     5,
		WindowSeconds: 600,
		NotifyChannel: "webhook",
		NotifyTarget:  "http://example.invalid/hook",
		Enabled:       true,
	}
	r, err := s.CreateRule(ctx, in, now)
	if err != nil {
		t.Fatal(err)
	}
	if r.ID == "" || !r.CreatedAt.Equal(now) {
		t.Fatalf("unexpected rule %+v", r)
	}
	rules, err := s.ListRules(ctx)
	if err != nil || len(rules) != 1 {
		t.Fatalf("list = %+v, %v", rules, err)
	}
	got := rules[0]
	if got.Name != in.Name || got.Filter != in.Filter || len(got.GroupBy) != 2 || got.GroupBy[0] != "principal" ||
		got.Threshold != 5 || got.WindowSeconds != 600 || !got.Enabled || got.NotifyTarget != in.NotifyTarget {
		t.Fatalf("round trip mismatch %+v", got)
	}

	if err := s.SetRuleEnabled(ctx, r.ID, false); err != nil {
		t.Fatal(err)
	}
	rules, _ = s.ListRules(ctx)
	if rules[0].Enabled {
		t.Fatal("rule still enabled")
	}
	if err := s.SetRuleEnabled(ctx, "nope", true); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("err = %v, want ErrAlarmNotFound", err)
	}

	t.Run("rejects invalid rules and stores nothing", func(t *testing.T) {
		bad := []AlarmRule{
			{Name: "x", GroupBy: []string{"principal"}, Threshold: 0, WindowSeconds: 60},
			{Name: "x", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 0},
			{Name: "x", GroupBy: []string{"principal; DROP TABLE audit_events"}, Threshold: 1, WindowSeconds: 60},
			{Name: "x", GroupBy: nil, Threshold: 1, WindowSeconds: 60},
			{Name: "", GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 60},
		}
		for i, b := range bad {
			if _, err := s.CreateRule(ctx, b, now); err == nil {
				t.Fatalf("case %d: expected error", i)
			}
		}
		rules, _ := s.ListRules(ctx)
		if len(rules) != 1 {
			t.Fatalf("rules = %d, want 1", len(rules))
		}
	})

	t.Run("delete removes rule and its incidents", func(t *testing.T) {
		if _, err := s.OpenIncident(ctx, r.ID, "k", 5, now, now); err != nil {
			t.Fatal(err)
		}
		if err := s.DeleteRule(ctx, r.ID); err != nil {
			t.Fatal(err)
		}
		if rules, _ := s.ListRules(ctx); len(rules) != 0 {
			t.Fatalf("rules = %d", len(rules))
		}
		if inc, _ := s.ListIncidents(ctx, ""); len(inc) != 0 {
			t.Fatalf("incidents = %d", len(inc))
		}
		if err := s.DeleteRule(ctx, r.ID); !errors.Is(err, ErrAlarmNotFound) {
			t.Fatalf("err = %v", err)
		}
	})
}

func TestAlarmIncidentLifecycle(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, "k1", 5, now, now)
	if err != nil {
		t.Fatal(err)
	}
	if inc.Status != IncidentOpen || inc.EventCount != 5 || inc.ClosedAt != nil {
		t.Fatalf("unexpected %+v", inc)
	}
	if _, err := s.OpenIncident(ctx, r.ID, "k1", 6, now, now); !errors.Is(err, ErrIncidentActive) {
		t.Fatalf("err = %v, want ErrIncidentActive", err)
	}
	if list, _ := s.ListIncidents(ctx, r.ID); len(list) != 1 || list[0].EventCount != 5 {
		t.Fatalf("list = %+v", list)
	}

	later := now.Add(time.Minute)
	if err := s.UpdateIncident(ctx, inc.ID, 7, later); err != nil {
		t.Fatal(err)
	}
	if err := s.AckIncident(ctx, inc.ID); err != nil {
		t.Fatal(err)
	}
	list, _ := s.ListIncidents(ctx, r.ID, IncidentAcknowledged)
	if len(list) != 1 || list[0].EventCount != 7 || !list[0].LastEventAt.Equal(later) {
		t.Fatalf("list = %+v", list)
	}
	if err := s.ResolveIncident(ctx, inc.ID, later); err != nil {
		t.Fatal(err)
	}
	list, _ = s.ListIncidents(ctx, r.ID, IncidentResolved)
	if len(list) != 1 || list[0].ClosedAt == nil || !list[0].ClosedAt.Equal(later) {
		t.Fatalf("list = %+v", list)
	}
	if err := s.AckIncident(ctx, inc.ID); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("ack resolved: err = %v", err)
	}
	// a resolved incident does not block a new one for the same key
	if _, err := s.OpenIncident(ctx, r.ID, "k1", 5, later, later); err != nil {
		t.Fatal(err)
	}
}

func TestGetRuleAndIncident(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	got, err := s.GetRule(ctx, r.ID)
	if err != nil || got.ID != r.ID || got.Name != "r" || !got.Enabled {
		t.Fatalf("GetRule = %+v, %v", got, err)
	}
	if _, err := s.GetRule(ctx, "nope"); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("missing rule err = %v", err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, "k", 3, now, now)
	if err != nil {
		t.Fatal(err)
	}
	gi, err := s.GetIncident(ctx, inc.ID)
	if err != nil || gi.ID != inc.ID || gi.EventCount != 3 || gi.Status != IncidentOpen {
		t.Fatalf("GetIncident = %+v, %v", gi, err)
	}
	if _, err := s.GetIncident(ctx, "nope"); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("missing incident err = %v", err)
	}
}

func TestCreateRuleValidationIsTyped(t *testing.T) {
	s := openAlarmStore(t)
	_, err := s.CreateRule(context.Background(), AlarmRule{Name: "r", GroupBy: []string{"bogus"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log"}, time.Now())
	if !errors.Is(err, ErrInvalidAlarmRule) {
		t.Fatalf("err = %v, want ErrInvalidAlarmRule", err)
	}
}

func tableHasColumn(t *testing.T, db *sql.DB, table, column string) (found, notNull bool, dflt string) {
	t.Helper()
	rows, err := db.Query("PRAGMA table_info(" + table + ")")
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	for rows.Next() {
		var cid, pk int
		var name, typ string
		var nn int
		var d sql.NullString
		if err := rows.Scan(&cid, &name, &typ, &nn, &d, &pk); err != nil {
			t.Fatal(err)
		}
		if name == column {
			return true, nn == 1, d.String
		}
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return false, false, ""
}

func TestAlarmNotificationsMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh schema has notification columns", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "fresh.db")
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		defer db.Close()
		found, nn, dflt := tableHasColumn(t, db, "alarm_rules", "silence_minutes")
		if !found || !nn || dflt != "0" {
			t.Fatalf("alarm_rules.silence_minutes = found %v notnull %v default %q", found, nn, dflt)
		}
		found, nn, _ = tableHasColumn(t, db, "alarm_incidents", "notified_at")
		if !found || nn {
			t.Fatalf("alarm_incidents.notified_at = found %v notnull %v", found, nn)
		}
	})

	t.Run("existing database upgrades preserving rows", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "legacy.db")
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `CREATE TABLE schema_migrations (
			version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
			t.Fatal(err)
		}
		ms, err := loadMigrations()
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range ms {
			if m.version > 5 {
				continue
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO alarm_rules
			(id, name, filter, group_by, threshold, window_seconds, notify_channel, notify_target, enabled, created_at)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
			"legacy-rule", "legacy", "{}", `["principal"]`, 1, 60, "log", "", 1, ts); err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO alarm_incidents
			(id, rule_id, group_key, status, event_count, opened_at, last_event_at, closed_at)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
			"legacy-inc", "legacy-rule", "{}", IncidentOpen, 1, ts, ts, nil); err != nil {
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}

		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		rules, err := s.ListRules(ctx)
		if err != nil || len(rules) != 1 {
			t.Fatalf("rules = %+v, %v", rules, err)
		}
		if rules[0].ID != "legacy-rule" || rules[0].SilenceMinutes != 0 {
			t.Fatalf("legacy rule = %+v", rules[0])
		}
		inc, err := s.GetIncident(ctx, "legacy-inc")
		if err != nil || inc.EventCount != 1 || inc.NotifiedAt != nil {
			t.Fatalf("legacy incident = %+v, %v", inc, err)
		}
	})
}

func TestIncidentContinuationAfterResolution(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	latest, err := s.LatestIncident(ctx, r.ID, "k1")
	if err != nil || latest != nil {
		t.Fatalf("latest before any incident = %+v, %v", latest, err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, "k1", 5, now, now)
	if err != nil {
		t.Fatal(err)
	}
	latest, err = s.LatestIncident(ctx, r.ID, "k1")
	if err != nil || latest == nil || latest.ID != inc.ID || latest.Status != IncidentOpen {
		t.Fatalf("latest open = %+v, %v", latest, err)
	}
	// Continuation only applies to a resolved incident.
	if err := s.ContinueIncident(ctx, inc.ID, 9, now.Add(time.Minute)); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("continue open err = %v, want ErrAlarmNotFound", err)
	}
	if err := s.MarkIncidentCleared(ctx, inc.ID, now); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("clear open err = %v, want ErrAlarmNotFound", err)
	}
	resolvedAt := now.Add(2 * time.Minute)
	if err := s.ResolveIncidentBy(ctx, inc.ID, "operator", resolvedAt); err != nil {
		t.Fatal(err)
	}
	continued := now.Add(3 * time.Minute)
	if err := s.ContinueIncident(ctx, inc.ID, 9, continued); err != nil {
		t.Fatal(err)
	}
	got, err := s.GetIncident(ctx, inc.ID)
	if err != nil || got.Status != IncidentResolved || got.EventCount != 9 || !got.LastEventAt.Equal(continued) {
		t.Fatalf("continued incident = %+v, %v", got, err)
	}
	firstClear := now.Add(4 * time.Minute)
	if err := s.MarkIncidentCleared(ctx, inc.ID, firstClear); err != nil {
		t.Fatal(err)
	}
	if err := s.MarkIncidentCleared(ctx, inc.ID, now.Add(5*time.Minute)); err != nil {
		t.Fatal(err)
	}
	got, _ = s.GetIncident(ctx, inc.ID)
	if got.ClearedAt == nil || !got.ClearedAt.Equal(firstClear) {
		t.Fatalf("cleared_at = %v, want first %v", got.ClearedAt, firstClear)
	}
	firstEscalation := now.Add(6 * time.Minute)
	if err := s.MarkIncidentEscalated(ctx, inc.ID, firstEscalation); err != nil {
		t.Fatal(err)
	}
	if err := s.MarkIncidentEscalated(ctx, inc.ID, now.Add(7*time.Minute)); err != nil {
		t.Fatal(err)
	}
	got, _ = s.GetIncident(ctx, inc.ID)
	if got.EscalatedAt == nil || !got.EscalatedAt.Equal(firstEscalation) {
		t.Fatalf("escalated_at = %v, want first %v", got.EscalatedAt, firstEscalation)
	}
	// A newer incident for the same group becomes the latest.
	inc2, err := s.OpenIncident(ctx, r.ID, "k1", 5, now.Add(8*time.Minute), now.Add(8*time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	latest, err = s.LatestIncident(ctx, r.ID, "k1")
	if err != nil || latest == nil || latest.ID != inc2.ID {
		t.Fatalf("latest after reopen = %+v, %v", latest, err)
	}
	if other, err := s.LatestIncident(ctx, r.ID, "other"); err != nil || other != nil {
		t.Fatalf("latest other group = %+v, %v", other, err)
	}
}

func TestListLatestResolvedIncidents(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	open := func(key string, at time.Time) Incident {
		t.Helper()
		inc, err := s.OpenIncident(ctx, r.ID, key, 1, at, at)
		if err != nil {
			t.Fatal(err)
		}
		return inc
	}
	resolve := func(inc Incident, at time.Time) {
		t.Helper()
		if err := s.ResolveIncident(ctx, inc.ID, at); err != nil {
			t.Fatal(err)
		}
	}
	a := open("k1", now)
	resolve(a, now.Add(time.Minute))
	b := open("k1", now.Add(5*time.Minute))
	resolve(b, now.Add(6*time.Minute))
	c := open("k2", now.Add(2*time.Minute))
	resolve(c, now.Add(2*time.Minute))
	_ = open("k2", now.Add(6*time.Minute)) // latest for k2 is active, so k2 is not listed
	e := open("k3", now.Add(3*time.Minute))
	resolve(e, now.Add(3*time.Minute))

	all, err := s.ListLatestResolvedIncidents(ctx, r.ID, 10)
	if err != nil {
		t.Fatal(err)
	}
	if len(all) != 2 || all[0].ID != b.ID || all[1].ID != e.ID {
		t.Fatalf("latest resolved = %+v, want %s then %s", all, b.ID, e.ID)
	}
	one, err := s.ListLatestResolvedIncidents(ctx, r.ID, 1)
	if err != nil || len(one) != 1 || one[0].ID != b.ID {
		t.Fatalf("limited latest resolved = %+v, %v", one, err)
	}
	if none, err := s.ListLatestResolvedIncidents(ctx, r.ID, 0); err != nil || none != nil {
		t.Fatalf("zero limit = %+v, %v", none, err)
	}
}

func TestAlarmRuleSilenceMinutes(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", SilenceMinutes: 15}, now)
	if err != nil {
		t.Fatal(err)
	}
	got, err := s.GetRule(ctx, r.ID)
	if err != nil || got.SilenceMinutes != 15 {
		t.Fatalf("rule silence = %+v, %v", got, err)
	}
	if _, err := s.CreateRule(ctx, AlarmRule{Name: "default", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log"}, now); err != nil {
		t.Fatal(err)
	}
	rules, _ := s.ListRules(ctx)
	if len(rules) != 2 {
		t.Fatalf("rules = %+v, want 2", rules)
	}
	for _, rule := range rules {
		if rule.Name == "default" && rule.SilenceMinutes != 0 {
			t.Fatalf("default silence rule = %+v", rule)
		}
	}
	if _, err := s.CreateRule(ctx, AlarmRule{Name: "negative", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", SilenceMinutes: -1}, now); !errors.Is(err, ErrInvalidAlarmRule) {
		t.Fatalf("negative silence err = %v, want ErrInvalidAlarmRule", err)
	}
	if rules, _ := s.ListRules(ctx); len(rules) != 2 {
		t.Fatalf("rejected rule stored: %d rules", len(rules))
	}
	if err := s.SetRuleSilenceMinutes(ctx, r.ID, 7); err != nil {
		t.Fatal(err)
	}
	if got, _ := s.GetRule(ctx, r.ID); got.SilenceMinutes != 7 {
		t.Fatalf("updated silence = %d, want 7", got.SilenceMinutes)
	}
	if err := s.SetRuleSilenceMinutes(ctx, r.ID, -1); !errors.Is(err, ErrInvalidAlarmRule) {
		t.Fatalf("negative update err = %v", err)
	}
	if err := s.SetRuleSilenceMinutes(ctx, "nope", 1); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("missing update err = %v", err)
	}
}

func seedPreviewAlarmEvent(t *testing.T, s *Store, id string, seq uint64, at time.Time, inst, category, action, principal string) {
	t.Helper()
	err := s.Insert(context.Background(), Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: inst, Engine: "sqlserver",
		Category: category, Action: action, Principal: principal, Success: false,
		Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
	})
	if err != nil {
		t.Fatal(err)
	}
}

func TestPreviewAlarmRuleRangesAndSample(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	events := []struct {
		id     string
		at     time.Time
		cat    string
		action string
		princ  string
	}{
		{"e1", now.Add(-30 * time.Minute), "login", "LOGIN_FAILED", "alice"},
		{"e2", now.Add(-3 * time.Hour), "login", "LOGIN_FAILED", "bob"},
		{"e3", now.Add(-72 * time.Hour), "login", "LOGIN_FAILED", "alice"},
		{"e4", now.Add(-40 * 24 * time.Hour), "login", "LOGIN_FAILED", "alice"},
		{"e5", now.Add(-10 * time.Minute), "ddl", "CREATE_TABLE", "alice"},
		{"e6", now.Add(-2 * time.Hour), "login", "LOGIN_SUCCESS", "alice"},
		{"e7", now.Add(-50 * 24 * time.Hour), "ddl", "CREATE_TABLE", "alice"},
	}
	for i, e := range events {
		seedPreviewAlarmEvent(t, s, e.id, uint64(i+1), e.at, "i1", e.cat, e.action, e.princ)
	}
	rule := AlarmRule{
		Filter:        AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy:       []string{"principal"},
		Threshold:     2,
		WindowSeconds: 600,
	}
	spans := map[string]time.Duration{
		"1h": time.Hour, "24h": 24 * time.Hour, "7d": 7 * 24 * time.Hour, "30d": 30 * 24 * time.Hour,
	}
	cases := []struct {
		name, rng         string
		wantMatched, want int64
	}{
		{"1h", "1h", 1, 2},
		{"24h", "24h", 2, 4},
		{"7d", "7d", 3, 5},
		{"30d", "30d", 3, 5},
		{"all", "all", 4, 7},
		{"default 24h", "", 2, 4},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			p, err := s.PreviewAlarmRule(ctx, rule, tc.rng, now)
			if err != nil {
				t.Fatal(err)
			}
			if p.Matched != tc.wantMatched || p.Total != tc.want {
				t.Fatalf("matched/total = %d/%d, want %d/%d", p.Matched, p.Total, tc.wantMatched, tc.want)
			}
			if !p.To.Equal(now) {
				t.Fatalf("to = %v, want %v", p.To, now)
			}
			if tc.rng == "all" {
				if !p.From.Equal(events[6].at) {
					t.Fatalf("all from = %v, want earliest %v", p.From, events[6].at)
				}
			} else if !p.From.Equal(now.Add(-spans[tc.rng])) && tc.rng != "" {
				t.Fatalf("from = %v", p.From)
			} else if tc.rng == "" && !p.From.Equal(now.Add(-24*time.Hour)) {
				t.Fatalf("default from = %v, want 24h", p.From)
			}
			if len(p.Sample) != int(min(tc.wantMatched, 5)) {
				t.Fatalf("sample = %d events, want %d", len(p.Sample), min(tc.wantMatched, 5))
			}
			for _, e := range p.Sample {
				if e.Category != "login" || e.Action != "LOGIN_FAILED" {
					t.Fatalf("sample contains non-matching event %+v", e)
				}
			}
		})
	}
}

func TestPreviewAlarmRuleSampleLimit(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	var seq uint64
	for i := 0; i < 7; i++ {
		seq++
		seedPreviewAlarmEvent(t, s, fmt.Sprintf("m%d", i), seq, now.Add(-time.Duration(i+2)*time.Second),
			"i1", "login", "LOGIN_FAILED", "alice")
	}
	seq++
	seedPreviewAlarmEvent(t, s, "other", seq, now.Add(-time.Second), "i1", "ddl", "CREATE_TABLE", "alice")
	rule := AlarmRule{Filter: AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 600}
	p, err := s.PreviewAlarmRule(ctx, rule, "24h", now)
	if err != nil {
		t.Fatal(err)
	}
	if p.Matched != 7 || p.Total != 8 || len(p.Sample) != 5 {
		t.Fatalf("matched/total/sample = %d/%d/%d, want 7/8/5", p.Matched, p.Total, len(p.Sample))
	}
	if p.Sample[0].ID != "m0" {
		t.Fatalf("sample newest first = %s, want m0", p.Sample[0].ID)
	}
	for _, e := range p.Sample {
		if e.ID == "other" || e.Action != "LOGIN_FAILED" {
			t.Fatalf("sample contains non-matching event %+v", e)
		}
	}
}

func TestPreviewAlarmRuleGroupsWindowOrderAndBreaching(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	var seq uint64
	add := func(princ string, n int, base time.Time) {
		for i := 0; i < n; i++ {
			seq++
			seedPreviewAlarmEvent(t, s, fmt.Sprintf("g%d", seq), seq, base.Add(time.Duration(i)*time.Second),
				"i1", "login", "LOGIN_FAILED", princ)
		}
	}
	aliceNewest := now.Add(-120 * time.Second).Add(4 * time.Second)
	add("alice", 5, now.Add(-120*time.Second))
	add("bob", 3, now.Add(-110*time.Second))
	add("carol", 3, now.Add(-105*time.Second))
	add("dave", 2, now.Add(-100*time.Second))
	add("alice", 4, now.Add(-30*time.Minute))
	rule := AlarmRule{
		Filter:        AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy:       []string{"principal", "instance_id"},
		Threshold:     3,
		WindowSeconds: 600,
	}
	p, err := s.PreviewAlarmRule(ctx, rule, "24h", now)
	if err != nil {
		t.Fatal(err)
	}
	if p.Matched != 17 || p.Total != 17 {
		t.Fatalf("matched/total = %d/%d, want 17/17", p.Matched, p.Total)
	}
	wantKeys := []string{
		`{"principal":"alice","instance_id":"i1"}`,
		`{"principal":"bob","instance_id":"i1"}`,
		`{"principal":"carol","instance_id":"i1"}`,
		`{"principal":"dave","instance_id":"i1"}`,
	}
	wantCounts := []int{5, 3, 3, 2}
	wantBreach := []bool{true, true, true, false}
	if len(p.Groups) != len(wantKeys) {
		t.Fatalf("groups = %+v, want %d", p.Groups, len(wantKeys))
	}
	for i, g := range p.Groups {
		if g.Key != wantKeys[i] || g.Count != wantCounts[i] || g.Breaching != wantBreach[i] {
			t.Fatalf("group %d = %+v, want key %s count %d breaching %v", i, g, wantKeys[i], wantCounts[i], wantBreach[i])
		}
	}
	if !p.Groups[0].LastAt.Equal(aliceNewest) {
		t.Fatalf("alice last_at = %v, want %v", p.Groups[0].LastAt, aliceNewest)
	}
	if p.BreachingGroups != 3 {
		t.Fatalf("breaching_groups = %d, want 3", p.BreachingGroups)
	}
}

func TestPreviewAlarmRuleBreachingGroupsBeyondLimit(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	for i := 0; i < 60; i++ {
		seedPreviewAlarmEvent(t, s, fmt.Sprintf("b%d", i), uint64(i+1), now.Add(-time.Duration(i+1)*time.Second),
			"i1", "login", "LOGIN_FAILED", fmt.Sprintf("p%02d", i))
	}
	rule := AlarmRule{
		Filter:        AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy:       []string{"principal"},
		Threshold:     1,
		WindowSeconds: 600,
	}
	p, err := s.PreviewAlarmRule(ctx, rule, "24h", now)
	if err != nil {
		t.Fatal(err)
	}
	if len(p.Groups) != 50 || p.BreachingGroups != 60 {
		t.Fatalf("groups = %d breaching_groups = %d, want 50 and 60", len(p.Groups), p.BreachingGroups)
	}
	if p.Groups[0].Key != `{"principal":"p00"}` || p.Groups[49].Key != `{"principal":"p49"}` {
		t.Fatalf("group keys = first %s last %s", p.Groups[0].Key, p.Groups[49].Key)
	}
	for _, g := range p.Groups {
		if !g.Breaching || g.Count != 1 {
			t.Fatalf("group = %+v", g)
		}
	}
}

func TestPreviewAlarmRuleValidationAndFilterRules(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	valid := AlarmRule{
		Filter:        AlarmFilter{Category: "login"},
		GroupBy:       []string{"principal"},
		Threshold:     2,
		WindowSeconds: 600,
	}
	cases := []struct {
		name string
		rule AlarmRule
		rng  string
		want error
	}{
		{"bad range", valid, "2h", ErrInvalidAlarmRange},
		{"zero threshold", func() AlarmRule { r := valid; r.Threshold = 0; return r }(), "24h", ErrInvalidAlarmRule},
		{"zero window", func() AlarmRule { r := valid; r.WindowSeconds = 0; return r }(), "24h", ErrInvalidAlarmRule},
		{"empty group_by", func() AlarmRule { r := valid; r.GroupBy = nil; return r }(), "24h", ErrInvalidAlarmRule},
		{"bad group_by", func() AlarmRule { r := valid; r.GroupBy = []string{"object_name"}; return r }(), "24h", ErrInvalidAlarmRule},
		{"bad category", func() AlarmRule { r := valid; r.Filter.Category = "bogus"; return r }(), "24h", ErrInvalidAlarmRule},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := s.PreviewAlarmRule(ctx, tc.rule, tc.rng, now); !errors.Is(err, tc.want) {
				t.Fatalf("err = %v, want %v", err, tc.want)
			}
		})
	}
	if _, err := s.CreateRule(ctx, AlarmRule{Name: "bad filter", Filter: AlarmFilter{Category: "bogus"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 60, NotifyChannel: "log"}, now); !errors.Is(err, ErrInvalidAlarmRule) {
		t.Fatalf("create with bad category err = %v, want ErrInvalidAlarmRule", err)
	}
	if rules, _ := s.ListRules(ctx); len(rules) != 0 {
		t.Fatalf("rejected rule stored: %+v", rules)
	}
}

func TestIncidentNotifiedAt(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, r.ID, "k1", 1, now, now)
	if err != nil {
		t.Fatal(err)
	}
	if inc.NotifiedAt != nil {
		t.Fatalf("new incident notified_at = %v", inc.NotifiedAt)
	}
	got, err := s.GetIncident(ctx, inc.ID)
	if err != nil || got.NotifiedAt != nil {
		t.Fatalf("incident = %+v, %v", got, err)
	}
	notified := now.Add(time.Minute)
	if err := s.MarkIncidentNotified(ctx, inc.ID, notified); err != nil {
		t.Fatal(err)
	}
	got, err = s.GetIncident(ctx, inc.ID)
	if err != nil || got.NotifiedAt == nil || !got.NotifiedAt.Equal(notified) {
		t.Fatalf("notified incident = %+v, %v", got, err)
	}
	last, err := s.LastNotifiedAt(ctx, r.ID, "k1")
	if err != nil || last == nil || !last.Equal(notified) {
		t.Fatalf("last notified = %v, %v", last, err)
	}
	if other, err := s.LastNotifiedAt(ctx, r.ID, "other"); err != nil || other != nil {
		t.Fatalf("other group last notified = %v, %v", other, err)
	}
	if err := s.MarkIncidentNotified(ctx, "nope", notified); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("missing incident err = %v", err)
	}
}

func TestUpdateRule(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	created := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	r, err := s.CreateRule(ctx, AlarmRule{
		Name: "original", Filter: AlarmFilter{Category: "login"},
		GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 60,
		SilenceMinutes: 15, NotifyChannel: "log", Enabled: true,
	}, created)
	if err != nil {
		t.Fatal(err)
	}
	var arrayFilter AlarmFilter
	if err := json.Unmarshal([]byte(`{"statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],"object":{"contains":"cli"}}`), &arrayFilter); err != nil {
		t.Fatal(err)
	}
	upd := r
	upd.Name = "edited"
	upd.Filter = arrayFilter
	upd.GroupBy = []string{"principal", "database_name"}
	upd.Threshold = 9
	upd.WindowSeconds = 900
	upd.SilenceMinutes = 0
	upd.NotifyChannel = "webhook"
	upd.NotifyTarget = "https://hook.example/x"
	upd.Enabled = false
	got, err := s.UpdateRule(ctx, upd)
	if err != nil {
		t.Fatal(err)
	}
	if got.ID != r.ID || !got.CreatedAt.Equal(created) {
		t.Fatalf("identity/created_at = %q/%v, want %q/%v", got.ID, got.CreatedAt, r.ID, created)
	}
	if got.Name != "edited" || got.Threshold != 9 || got.WindowSeconds != 900 || got.SilenceMinutes != 0 ||
		got.NotifyChannel != "webhook" || got.NotifyTarget != "https://hook.example/x" || got.Enabled ||
		len(got.GroupBy) != 2 || got.GroupBy[1] != "database_name" {
		t.Fatalf("updated rule = %+v", got)
	}
	gf, _ := json.Marshal(got.Filter)
	wf, _ := json.Marshal(arrayFilter)
	if string(gf) != string(wf) {
		t.Fatalf("filter = %s, want %s", gf, wf)
	}
	stored, err := s.GetRule(ctx, r.ID)
	if err != nil || !stored.CreatedAt.Equal(created) {
		t.Fatalf("stored rule = %+v, %v", stored, err)
	}
	sf, _ := json.Marshal(stored.Filter)
	if string(sf) != string(wf) {
		t.Fatalf("stored filter = %s, want %s", sf, wf)
	}

	if _, err := s.UpdateRule(ctx, AlarmRule{ID: "nope", Name: "x", GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 60, NotifyChannel: "log"}); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("missing rule err = %v, want ErrAlarmNotFound", err)
	}

	t.Run("rejects invalid updates and keeps the stored rule", func(t *testing.T) {
		bad := []AlarmRule{
			func() AlarmRule { b := upd; b.Name = " "; return b }(),
			func() AlarmRule { b := upd; b.GroupBy = nil; return b }(),
			func() AlarmRule { b := upd; b.GroupBy = []string{"object_name"}; return b }(),
			func() AlarmRule { b := upd; b.Threshold = 0; return b }(),
			func() AlarmRule { b := upd; b.WindowSeconds = 0; return b }(),
			func() AlarmRule { b := upd; b.SilenceMinutes = -1; return b }(),
			func() AlarmRule { b := upd; b.Filter.Category = "bogus"; return b }(),
		}
		for i, b := range bad {
			if _, err := s.UpdateRule(ctx, b); !errors.Is(err, ErrInvalidAlarmRule) {
				t.Fatalf("case %d: err = %v, want ErrInvalidAlarmRule", i, err)
			}
		}
		stored, err := s.GetRule(ctx, r.ID)
		if err != nil || stored.Name != "edited" || stored.Threshold != 9 {
			t.Fatalf("rejected update changed the rule: %+v, %v", stored, err)
		}
	})
}

func TestCountGroupsFromMinCount(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	var seq uint64
	add := func(princ string, n int) {
		for i := 0; i < n; i++ {
			seq++
			seedPreviewAlarmEvent(t, s, fmt.Sprintf("c%d", seq), seq, now.Add(-time.Duration(i+1)*time.Second),
				"i1", "login", "LOGIN_FAILED", princ)
		}
	}
	add("alice", 3)
	add("bob", 5)
	rule := AlarmRule{Name: "r", Filter: AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 5, WindowSeconds: 600}
	breaching, err := s.CountGroups(ctx, rule, now.Add(-10*time.Minute), now)
	if err != nil || len(breaching) != 1 || breaching[0].Count != 5 {
		t.Fatalf("thresholded groups = %+v, %v", breaching, err)
	}
	seen, err := s.CountGroupsFrom(ctx, rule, now.Add(-10*time.Minute), now, 1)
	if err != nil || len(seen) != 2 {
		t.Fatalf("min-count groups = %+v, %v", seen, err)
	}
	var aliceCount, bobCount int
	for _, g := range seen {
		switch g.Key {
		case `{"principal":"alice"}`:
			aliceCount = g.Count
		case `{"principal":"bob"}`:
			bobCount = g.Count
		}
	}
	if aliceCount != 3 || bobCount != 5 {
		t.Fatalf("min-count groups = %+v, want alice 3 and bob 5", seen)
	}
}

func TestFirstGroupEvent(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	var seq uint64
	add := func(princ string, n int, end time.Time) {
		for i := 0; i < n; i++ {
			seq++
			seedPreviewAlarmEvent(t, s, fmt.Sprintf("c%d", seq), seq, end.Add(-time.Duration(i)*time.Minute),
				"i1", "login", "LOGIN_FAILED", princ)
		}
	}
	add("alice", 2, now.Add(-30*time.Minute))
	add("alice", 2, now.Add(-5*time.Minute))
	add("bob", 2, now.Add(-20*time.Minute))
	rule := AlarmRule{Name: "r", Filter: AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal"}, Threshold: 5, WindowSeconds: 600}

	first, err := s.FirstGroupEvent(ctx, rule, `{"principal":"alice"}`, now.Add(-time.Hour), now)
	if err != nil || !first.Equal(now.Add(-31*time.Minute)) {
		t.Fatalf("alice first = %v, %v, want %v", first, err, now.Add(-31*time.Minute))
	}
	// The range is half-open: events at or after from are included.
	first, err = s.FirstGroupEvent(ctx, rule, `{"principal":"alice"}`, now.Add(-29*time.Minute), now)
	if err != nil || !first.Equal(now.Add(-6*time.Minute)) {
		t.Fatalf("alice in range = %v, %v, want %v", first, err, now.Add(-6*time.Minute))
	}
	// No matching event of the group in range: zero time, no error.
	first, err = s.FirstGroupEvent(ctx, rule, `{"principal":"carol"}`, now.Add(-time.Hour), now)
	if err != nil || !first.IsZero() {
		t.Fatalf("carol first = %v, %v, want zero", first, err)
	}
	// A malformed group key is an error, not a silent empty result.
	if _, err := s.FirstGroupEvent(ctx, rule, `not json`, now.Add(-time.Hour), now); err == nil {
		t.Fatal("expected an error for a malformed group key")
	}
}
