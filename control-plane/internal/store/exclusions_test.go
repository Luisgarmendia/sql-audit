package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

var exNow = time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)

func exOpen(t *testing.T) *Store {
	t.Helper()
	return openAlarmStore(t)
}

func exInstance(t *testing.T, s *Store, id string) {
	t.Helper()
	if err := s.CreateInstance(context.Background(), InstanceRecord{ID: id, Name: id, Engine: "sqlserver", Host: "h", Port: 1433}); err != nil {
		t.Fatal(err)
	}
}

func strp(s string) *string { return &s }

// exEvent inserts an event and, when app is non-empty, its application_name.
func exEvent(t *testing.T, s *Store, n int, inst string, age time.Duration, principal, action string, db, host, obj, app *string) {
	t.Helper()
	id := fmt.Sprintf("ev-%d", n)
	e := Event{
		ID: id, OccurredAt: exNow.Add(-age), ReceivedAt: exNow, InstanceID: inst, DatabaseName: db,
		Engine: "sqlserver", Category: "dml", Action: action, Principal: principal, ClientHost: host,
		ObjectName: obj, Success: true, Severity: "info", SessionID: "s", SequenceNo: uint64(n), Raw: "{}",
	}
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
	if app != nil {
		if _, err := s.db.Exec(`UPDATE audit_events SET application_name = ? WHERE id = ?`, *app, id); err != nil {
			t.Fatal(err)
		}
	}
}

func TestMigration0004FreshDB(t *testing.T) {
	s := exOpen(t)
	for _, tbl := range []string{"exclusion_rules"} {
		if _, err := s.db.Exec(`SELECT id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at FROM ` + tbl); err != nil {
			t.Fatalf("%s: %v", tbl, err)
		}
	}
	if _, err := s.db.Exec(`SELECT application_name FROM audit_events`); err != nil {
		t.Fatalf("application_name: %v", err)
	}
	// DB-level constraints back up the application validation.
	bad := []string{
		`INSERT INTO exclusion_rules (id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at) VALUES ('a','nope',NULL,'principal','x',1,'','t','t')`,
		`INSERT INTO exclusion_rules (id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at) VALUES ('b','global',NULL,'nope','x',1,'','t','t')`,
		`INSERT INTO exclusion_rules (id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at) VALUES ('c','instance',NULL,'principal','x',1,'','t','t')`,
		`INSERT INTO exclusion_rules (id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at) VALUES ('d','global','i1','principal','x',1,'','t','t')`,
	}
	for _, q := range bad {
		if _, err := s.db.Exec(q); err == nil {
			t.Errorf("constraint did not reject %s", q)
		}
	}
}

func TestMigration0004UpgradesExisting0003DB(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v3.db")
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`CREATE TABLE schema_migrations (
		version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
		t.Fatal(err)
	}
	for i, name := range []string{"0001_init.sql", "0002_instances_factory.sql", "0003_instance_agent_config.sql"} {
		body, err := os.ReadFile(filepath.Join("migrations", name))
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.Exec(string(body)); err != nil {
			t.Fatalf("apply %s: %v", name, err)
		}
		if _, err := db.Exec(`INSERT INTO schema_migrations (version, name, applied_at) VALUES (?, ?, '2026-01-02T03:04:05.000000000Z')`, i+1, name); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := db.Exec(`INSERT INTO audit_events (id, occurred_at, received_at, instance_id, engine, category, action,
		principal, success, severity, session_id, sequence_no, raw)
		VALUES ('old', '2026-01-02T03:04:05.000000000Z', '2026-01-02T03:04:05.000000000Z', 'i', 'sqlserver', 'dml', 'SELECT',
		'sa', 1, 'info', 's', 1, '{}')`); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := Open(path)
	if err != nil {
		t.Fatalf("open upgraded db: %v", err)
	}
	defer s.Close()
	var app sql.NullString
	var principal string
	if err := s.db.QueryRow(`SELECT principal, application_name FROM audit_events WHERE id = 'old'`).Scan(&principal, &app); err != nil {
		t.Fatal(err)
	}
	if principal != "sa" || app.Valid {
		t.Fatalf("upgraded row principal=%q app=%v", principal, app)
	}
	var n int
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM schema_migrations WHERE version = 4`).Scan(&n); err != nil || n != 1 {
		t.Fatalf("migration 0004 records = %d, err %v", n, err)
	}
	if rs, err := s.ListExclusions(context.Background(), ""); err != nil || len(rs) != 0 {
		t.Fatalf("list = %v, %v", rs, err)
	}
}

func TestGlobMatch(t *testing.T) {
	tests := []struct {
		pattern, value string
		want           bool
	}{
		{"svc_*", "svc_backup", true},
		{"svc_*", "SVC_Backup", true},
		{"svc_*", "xsvc_backup", false},
		{"svc_*", "svc_", true},
		{"*backup*", "nightly_BACKUP_job", true},
		{"*backup*", "restore", false},
		{"a?c", "abc", true},
		{"a?c", "ac", false},
		{"a?c", "abbc", false},
		{"?", "é", true},
		{"a*b*c", "aXXbYYc", true},
		{"a*b*c", "aXXbYY", false},
		{"**", "", true},
		{"%", "%", true},
		{"%", "abc", false},
		{"a_c", "abc", false},
		{"a_c", "a_c", true},
		{"a\\c", "a\\c", true},
		{"exact", "exact", true},
		{"exact", "exact2", false},
		// Agent parity (agent-core exclusions.rs tests).
		{"a[*]b", "A*B", true},
		{"a[*]b", "axb", false},
		{"what[?]*", "what?abc", true},
		{"what[?]", "whatz", false},
		{"[[]x", "[X", true},
		{"[[]x", "x", false},
		{"[x", "[x", true},
		{"a[b]", "a[b]", true},
		{`CONTOSO\*`, `CONTOSO\jdoe`, true},
		{`CONTOSO\*`, "CONTOSOX", false},
		{`x\\y`, `x\\y`, true},
		{`x\\y`, `x\y`, false},
	}
	for _, tc := range tests {
		t.Run(tc.pattern+"/"+tc.value, func(t *testing.T) {
			if got := GlobMatch(tc.pattern, tc.value); got != tc.want {
				t.Fatalf("GlobMatch(%q, %q) = %v, want %v", tc.pattern, tc.value, got, tc.want)
			}
		})
	}
}

func TestGlobToLike(t *testing.T) {
	tests := []struct{ in, want string }{
		{"svc_*", `svc\_%`},
		{"a?c", `a_c`},
		{"100%", `100\%`},
		{`a\b`, `a\\b`},
		{"*", "%"},
		{"a[*]b", "a*b"},
		{"what[?]*", "what?%"},
		{"[[]x_*", `[x\_%`},
		{"[x", "[x"},
		{"a[b]", "a[b]"},
		{`CONTOSO\*`, `CONTOSO\\%`},
	}
	for _, tc := range tests {
		if got := GlobToLike(tc.in); got != tc.want {
			t.Errorf("GlobToLike(%q) = %q, want %q", tc.in, got, tc.want)
		}
	}
}

func TestValidateExclusionPattern(t *testing.T) {
	tests := []struct {
		name    string
		pattern string
		ok      bool
	}{
		{"simple", "svc_*", true},
		{"max length", strings.Repeat("a", 256), true},
		{"empty", "", false},
		{"too long", strings.Repeat("a", 257), false},
		{"newline", "a\nb", false},
		{"nul", "a\x00b", false},
		{"tab", "a\tb", false},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			err := ValidateExclusionPattern(tc.pattern)
			if tc.ok && err != nil {
				t.Fatalf("err = %v", err)
			}
			if !tc.ok && !errors.Is(err, ErrInvalidExclusion) {
				t.Fatalf("err = %v, want ErrInvalidExclusion", err)
			}
		})
	}
}

func TestExclusionCRUD(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exInstance(t, s, "i1")

	g, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "principal", Pattern: "svc_*", Enabled: true, Note: "noise"}, exNow)
	if err != nil {
		t.Fatal(err)
	}
	if g.ID == "" || g.InstanceID != nil || !g.CreatedAt.Equal(exNow) || !g.UpdatedAt.Equal(exNow) {
		t.Fatalf("unexpected %+v", g)
	}
	got, err := s.GetExclusion(ctx, g.ID)
	if err != nil || got.Pattern != "svc_*" || got.Note != "noise" || !got.Enabled || got.InstanceID != nil {
		t.Fatalf("round trip %+v, %v", got, err)
	}

	later := exNow.Add(time.Minute)
	patch := ExclusionPatch{Pattern: strp("svc_?"), Enabled: new(bool), Note: strp("n2")}
	u, err := s.UpdateExclusion(ctx, g.ID, patch, later)
	if err != nil {
		t.Fatal(err)
	}
	if u.Pattern != "svc_?" || u.Enabled || u.Note != "n2" || !u.UpdatedAt.Equal(later) || !u.CreatedAt.Equal(exNow) {
		t.Fatalf("patched %+v", u)
	}
	got, _ = s.GetExclusion(ctx, g.ID)
	if got.Pattern != u.Pattern || got.Enabled != u.Enabled || got.Note != u.Note || !got.UpdatedAt.Equal(u.UpdatedAt) {
		t.Fatalf("stored %+v != returned %+v", got, u)
	}

	// invalid pattern leaves the rule unchanged
	if _, err := s.UpdateExclusion(ctx, g.ID, ExclusionPatch{Pattern: strp("")}, later.Add(time.Hour)); !errors.Is(err, ErrInvalidExclusion) {
		t.Fatalf("err = %v", err)
	}
	got, _ = s.GetExclusion(ctx, g.ID)
	if got.Pattern != "svc_?" || !got.UpdatedAt.Equal(later) {
		t.Fatalf("changed after rejected patch: %+v", got)
	}

	if _, err := s.UpdateExclusion(ctx, "nope", patch, later); !errors.Is(err, ErrExclusionNotFound) {
		t.Fatalf("update missing err = %v", err)
	}
	if err := s.deleteForTest(ctx, "nope"); !errors.Is(err, ErrExclusionNotFound) {
		t.Fatalf("delete missing err = %v", err)
	}
	if err := s.deleteForTest(ctx, g.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.GetExclusion(ctx, g.ID); !errors.Is(err, ErrExclusionNotFound) {
		t.Fatalf("get after delete err = %v", err)
	}
}

func TestCreateExclusionValidation(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exInstance(t, s, "i1")
	tests := []struct {
		name string
		rule ExclusionRule
		want error
	}{
		{"bad scope", ExclusionRule{Scope: "team", Field: "principal", Pattern: "x"}, ErrInvalidExclusion},
		{"empty scope", ExclusionRule{Field: "principal", Pattern: "x"}, ErrInvalidExclusion},
		{"bad field", ExclusionRule{Scope: "global", Field: "category", Pattern: "x"}, ErrInvalidExclusion},
		{"instance missing id", ExclusionRule{Scope: "instance", Field: "principal", Pattern: "x"}, ErrInvalidExclusion},
		{"instance empty id", ExclusionRule{Scope: "instance", InstanceID: strp(""), Field: "principal", Pattern: "x"}, ErrInvalidExclusion},
		{"global with instance", ExclusionRule{Scope: "global", InstanceID: strp("i1"), Field: "principal", Pattern: "x"}, ErrInvalidExclusion},
		{"empty pattern", ExclusionRule{Scope: "global", Field: "principal"}, ErrInvalidExclusion},
		{"control char", ExclusionRule{Scope: "global", Field: "principal", Pattern: "a\x01"}, ErrInvalidExclusion},
		{"unknown instance", ExclusionRule{Scope: "instance", InstanceID: strp("zzz"), Field: "principal", Pattern: "x"}, ErrExclusionInstanceNotFound},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := s.CreateExclusion(ctx, tc.rule, exNow); !errors.Is(err, tc.want) {
				t.Fatalf("err = %v, want %v", err, tc.want)
			}
		})
	}
	if rs, err := s.ListExclusions(ctx, ""); err != nil || len(rs) != 0 {
		t.Fatalf("rejected input stored rules: %v, %v", rs, err)
	}
	for _, f := range ExclusionFields {
		if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "instance", InstanceID: strp("i1"), Field: f, Pattern: "x", Enabled: true}, exNow); err != nil {
			t.Errorf("field %s: %v", f, err)
		}
	}
}

func TestListAndEffectiveExclusions(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exInstance(t, s, "i1")
	exInstance(t, s, "i2")
	mk := func(scope string, inst *string, pattern string, enabled bool, at time.Duration) ExclusionRule {
		r, err := s.CreateExclusion(ctx, ExclusionRule{Scope: scope, InstanceID: inst, Field: "principal", Pattern: pattern, Enabled: enabled}, exNow.Add(at))
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	g1 := mk("global", nil, "g1", true, 0)
	mk("global", nil, "g-off", false, time.Second)
	a1 := mk("instance", strp("i1"), "a1", true, 2*time.Second)
	mk("instance", strp("i1"), "a-off", false, 3*time.Second)
	mk("instance", strp("i2"), "b1", true, 4*time.Second)
	g2 := mk("global", nil, "g2", true, 5*time.Second)

	pats := func(rs []ExclusionRule) string {
		var p []string
		for _, r := range rs {
			p = append(p, r.Pattern)
		}
		return strings.Join(p, ",")
	}
	all, err := s.ListExclusions(ctx, "")
	if err != nil || pats(all) != "g1,g-off,a1,a-off,b1,g2" {
		t.Fatalf("list all = %s, %v", pats(all), err)
	}
	i1, _ := s.ListExclusions(ctx, "i1")
	if pats(i1) != "g1,g-off,a1,a-off,g2" {
		t.Fatalf("list i1 = %s", pats(i1))
	}
	eff, err := s.EffectiveExclusions(ctx, "i1")
	if err != nil || pats(eff) != "g1,a1,g2" || eff[0].ID != g1.ID || eff[1].ID != a1.ID || eff[2].ID != g2.ID {
		t.Fatalf("effective i1 = %s, %v", pats(eff), err)
	}
	eff, _ = s.EffectiveExclusions(ctx, "i2")
	if pats(eff) != "g1,b1,g2" {
		t.Fatalf("effective i2 = %s", pats(eff))
	}
	eff, _ = s.EffectiveExclusions(ctx, "unknown")
	if pats(eff) != "g1,g2" {
		t.Fatalf("effective unknown = %s", pats(eff))
	}
}

func TestEffectiveExclusionsOrderTiesByCreation(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exInstance(t, s, "i1")
	const n = 20
	created := make([]ExclusionRule, 0, n)
	for i := 0; i < n; i++ {
		r, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "principal", Pattern: fmt.Sprintf("p%02d", i), Enabled: true}, exNow)
		if err != nil {
			t.Fatal(err)
		}
		created = append(created, r)
	}
	checkOrder := func(name string, got []ExclusionRule) {
		t.Helper()
		if len(got) != n {
			t.Fatalf("%s len = %d, want %d", name, len(got), n)
		}
		for i := range got {
			if got[i].ID != created[i].ID {
				t.Fatalf("%s[%d] = %s (%s), want %s (%s)", name, i, got[i].ID, got[i].Pattern, created[i].ID, created[i].Pattern)
			}
		}
	}
	eff, err := s.EffectiveExclusions(ctx, "i1")
	if err != nil {
		t.Fatal(err)
	}
	checkOrder("effective", eff)
	all, err := s.ListExclusions(ctx, "")
	if err != nil {
		t.Fatal(err)
	}
	checkOrder("list", all)
}

func TestPreviewExclusion(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	n := 0
	add := func(inst string, age time.Duration, principal string, obj *string) {
		n++
		exEvent(t, s, n, inst, age, principal, "SELECT", strp("db"), nil, obj, nil)
	}
	h := time.Hour
	add("i1", h, "svc_backup", nil)
	add("i1", h, "svc_backup", nil)
	add("i1", h, "SVC_report", nil)
	add("i1", h, "alice", nil)
	add("i2", h, "svc_x", nil)
	add("i1", 48*h, "svc_old", nil) // outside 24h
	add("i1", h, "bob", strp("100%_done"))
	add("i1", h, "bob", strp("100Xdone"))
	add("i1", h, "bob", strp("100%_done"))

	tests := []struct {
		name                   string
		field, pattern, inst   string
		rng                    string
		matched, total         int64
		wantRange              string
		firstSample            string
		firstCount, numSamples int64
	}{
		{"prefix glob all instances", "principal", "svc_*", "", "", 4, 8, "24h", "svc_backup", 2, 3},
		{"scoped to instance", "principal", "svc_*", "i1", "24h", 3, 7, "24h", "svc_backup", 2, 2},
		{"wider range", "principal", "svc_*", "i1", "7d", 4, 8, "7d", "svc_backup", 2, 3},
		{"contains case-insensitive", "principal", "*BACKUP*", "", "24h", 2, 8, "24h", "svc_backup", 2, 1},
		{"question mark", "principal", "bo?", "", "24h", 3, 8, "24h", "bob", 3, 1},
		{"like escaping percent underscore", "object", "100%_done", "", "24h", 2, 8, "24h", "100%_done", 2, 1},
		{"underscore is literal", "object", "100_done", "", "24h", 0, 8, "24h", "", 0, 0},
		{"no match", "principal", "zzz*", "", "24h", 0, 8, "24h", "", 0, 0},
		{"star matches events without the value, as the agent does", "application", "*", "", "24h", 8, 8, "24h", "", 0, 0},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			p, err := s.previewForTest(ctx, tc.field, tc.pattern, tc.inst, tc.rng, exNow)
			if err != nil {
				t.Fatal(err)
			}
			if p.Matched != tc.matched || p.Total != tc.total || p.Range != tc.wantRange || int64(len(p.Samples)) != tc.numSamples {
				t.Fatalf("preview = %+v", p)
			}
			if tc.numSamples > 0 && (p.Samples[0].Value != tc.firstSample || p.Samples[0].Count != tc.firstCount) {
				t.Fatalf("samples = %+v", p.Samples)
			}
		})
	}

	// samples are capped at 5
	for i := 0; i < 7; i++ {
		add("i3", h, fmt.Sprintf("cap_%d", i), nil)
	}
	p, err := s.previewForTest(ctx, "principal", "cap_*", "i3", "24h", exNow)
	if err != nil || p.Matched != 7 || len(p.Samples) != 5 {
		t.Fatalf("capped preview = %+v, %v", p, err)
	}

	for name, call := range map[string]func() error{
		"bad field":   func() error { _, err := s.previewForTest(ctx, "category", "x", "", "", exNow); return err },
		"bad pattern": func() error { _, err := s.previewForTest(ctx, "principal", "", "", "", exNow); return err },
	} {
		if err := call(); !errors.Is(err, ErrInvalidExclusion) {
			t.Errorf("%s err = %v", name, err)
		}
	}
	if _, err := s.previewForTest(ctx, "principal", "x", "", "1y", exNow); !errors.Is(err, ErrInvalidDashboardRange) {
		t.Errorf("bad range err = %v", err)
	}
}

func TestSuggestExclusions(t *testing.T) {
	ctx := context.Background()
	s := exOpen(t)
	exInstance(t, s, "i1")
	n := 0
	h := time.Hour
	// 12 distinct principals p00..p11 with p00 noisiest; counts descend.
	for i := 0; i < 12; i++ {
		for j := 0; j < 12-i; j++ {
			n++
			exEvent(t, s, n, "i1", h, fmt.Sprintf("p%02d", i), "SELECT", strp("db1"), strp("10.0.0.1"), nil, strp("SSMS"))
		}
	}
	n++
	exEvent(t, s, n, "i2", h, "other", "INSERT", nil, nil, nil, nil)
	n++
	exEvent(t, s, n, "i1", 60*h, "stale", "SELECT", nil, nil, nil, nil) // outside 24h

	if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "principal", Pattern: "P0?", Enabled: true}, exNow); err != nil {
		t.Fatal(err)
	}
	if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "instance", InstanceID: strp("i1"), Field: "application", Pattern: "ssms", Enabled: true}, exNow); err != nil {
		t.Fatal(err)
	}
	// disabled rule and other-instance rule must not flag anything
	if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "global", Field: "action", Pattern: "SELECT", Enabled: false}, exNow); err != nil {
		t.Fatal(err)
	}
	exInstance(t, s, "i2")
	if _, err := s.CreateExclusion(ctx, ExclusionRule{Scope: "instance", InstanceID: strp("i2"), Field: "database", Pattern: "db1", Enabled: true}, exNow); err != nil {
		t.Fatal(err)
	}

	sg, err := s.SuggestExclusions(ctx, "i1", "", exNow)
	if err != nil {
		t.Fatal(err)
	}
	if sg.Range != "24h" || sg.Total != 78 {
		t.Fatalf("range/total = %s/%d", sg.Range, sg.Total)
	}
	for _, f := range ExclusionFields {
		if _, ok := sg.Fields[f]; !ok {
			t.Errorf("field %s missing", f)
		}
	}
	pr := sg.Fields["principal"]
	if len(pr) != 10 || pr[0].Value != "p00" || pr[0].Count != 12 || pr[9].Value != "p09" || pr[9].Count != 3 {
		t.Fatalf("principal top10 = %+v", pr)
	}
	for i, x := range pr {
		wantEx := i <= 9 // P0? matches p00..p09
		if x.Excluded != wantEx {
			t.Errorf("principal %s excluded = %v", x.Value, x.Excluded)
		}
	}
	if a := sg.Fields["application"]; len(a) != 1 || a[0].Value != "SSMS" || a[0].Count != 78 || !a[0].Excluded {
		t.Fatalf("application = %+v", a)
	}
	if a := sg.Fields["action"]; len(a) != 1 || a[0].Excluded {
		t.Fatalf("action (disabled rule) = %+v", a)
	}
	if d := sg.Fields["database"]; len(d) != 1 || d[0].Value != "db1" || d[0].Excluded {
		t.Fatalf("database (other-instance rule) = %+v", d)
	}
	if c := sg.Fields["client_host"]; len(c) != 1 || c[0].Value != "10.0.0.1" {
		t.Fatalf("client_host = %+v", c)
	}
	if o := sg.Fields["object"]; o == nil || len(o) != 0 {
		t.Fatalf("object = %#v, want empty non-nil", o)
	}

	// all instances, wider range: global rules only for the excluded flag
	all, err := s.SuggestExclusions(ctx, "", "7d", exNow)
	if err != nil || all.Range != "7d" || all.Total != 80 {
		t.Fatalf("all = %+v, %v", all, err)
	}
	if a := all.Fields["application"]; len(a) != 1 || a[0].Excluded {
		t.Fatalf("instance rule applied without instance: %+v", a)
	}
	if _, err := s.SuggestExclusions(ctx, "", "2h", exNow); !errors.Is(err, ErrInvalidDashboardRange) {
		t.Fatalf("bad range err = %v", err)
	}
}

func TestGlobToAuditLike(t *testing.T) {
	tests := []struct{ in, want string }{
		{"svc_*", `svc[_]%`},
		{"a?c", `a_c`},
		{"100%", `100[%]`},
		{`CONTOSO\*`, `CONTOSO\%`},
		{"[[]x_*", `[[]x[_]%`},
		{"[x", "[[]x"},
		{"a[*]b", "a*b"},
		{"what[?]*", "what?%"},
		{"it's", "it's"},
		{"café_*", "café[_]%"},
	}
	for _, tc := range tests {
		if got := GlobToAuditLike(tc.in); got != tc.want {
			t.Errorf("GlobToAuditLike(%q) = %q, want %q", tc.in, got, tc.want)
		}
	}
}

func TestServerSideExclusionField(t *testing.T) {
	for field, want := range map[string]bool{
		"principal": true, "database": true, "application": true, "object": true,
		"action": false, "client_host": false, "bogus": false,
	} {
		if got := ServerSideExclusionField(field); got != want {
			t.Errorf("ServerSideExclusionField(%q) = %v, want %v", field, got, want)
		}
	}
}

func (s *Store) deleteForTest(ctx context.Context, id string) error {
	return s.DeleteExclusion(ctx, id, "tester", exNow)
}

func (s *Store) previewForTest(ctx context.Context, field, pattern, instanceID, rng string, now time.Time) (ExclusionPreview, error) {
	return s.PreviewExclusion(ctx, ExclusionRule{Field: field, Pattern: pattern}, instanceID, rng, now)
}
