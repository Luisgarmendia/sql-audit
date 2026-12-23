package store

import (
	"context"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

const principalIndex = "idx_audit_events_principal_occurred"

func openPerfStore(t *testing.T) *Store {
	t.Helper()
	s, err := Open(filepath.Join(t.TempDir(), "perf.db"))
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s
}

func queryPlan(t *testing.T, s *Store, query string, args ...any) string {
	t.Helper()
	rows, err := s.db.Query("EXPLAIN QUERY PLAN "+query, args...)
	if err != nil {
		t.Fatalf("explain %s: %v", query, err)
	}
	defer rows.Close()
	var plan []string
	for rows.Next() {
		var id, parent, unused int
		var detail string
		if err := rows.Scan(&id, &parent, &unused, &detail); err != nil {
			t.Fatal(err)
		}
		plan = append(plan, detail)
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	return strings.Join(plan, "; ")
}

// Every query of an exact-principal report searches the principal index, with
// and without an instance filter, on a database that never ran ANALYZE.
func TestReportPrincipalUsesPrincipalIndex(t *testing.T) {
	s := openPerfStore(t)
	from := time.Date(2026, 2, 2, 0, 0, 0, 0, time.UTC)
	probe := queryPlan(t, s, nulSuffixedPrincipalSQL, "a\x00", "a\x01")
	if !strings.Contains(probe, principalIndex+" (<expr>>? AND <expr><?)") {
		t.Errorf("NUL probe plan = %q, want a search of %s", probe, principalIndex)
	}
	for _, instance := range []string{"", "i1"} {
		for _, principal := range []string{"Alice", `dom\svc_%`, "a[*]b"} {
			sc, err := s.principalScope(context.Background(), principal, instance)
			if err != nil {
				t.Fatal(err)
			}
			where, args := sc.conds(from, from.Add(24*time.Hour))
			queries := map[string]string{
				"summary":        reportSummarySQL(where),
				"series":         reportSeriesSQL(where),
				"by instance":    reportByInstanceSQL(where),
				"instance count": reportInstanceCountSQL(where),
			}
			for _, column := range []string{"action", "object_name", "database_name", "client_host"} {
				queries["top "+column] = reportTopSQL(where, column)
			}
			for name, query := range queries {
				a := slices.Clone(args)
				if name == "by instance" || strings.HasPrefix(name, "top ") {
					a = append(a, 10)
				}
				plan := queryPlan(t, s, query, a...)
				t.Logf("principal=%q instance=%q %s: %s", principal, instance, name, plan)
				want := principalIndex + " (<expr>=? AND occurred_at>? AND occurred_at<?)"
				if !strings.Contains(plan, want) {
					t.Errorf("principal=%q instance=%q %s plan = %q, want %q", principal, instance, name, plan, want)
				}
			}
		}
	}
}

// The indexed filter of a principal report returns the rows the plain
// case-insensitive LIKE predicate returns, for exact names and wildcards.
func TestReportPrincipalScopeMatchesLike(t *testing.T) {
	s := openPerfStore(t)
	ctx := context.Background()
	from := time.Date(2026, 2, 2, 0, 0, 0, 0, time.UTC)
	to := from.Add(24 * time.Hour)
	names := []string{
		"alice", "Alice", "ALICE", "alice ", " alice", "alice2", "alic", "alicia",
		"José", "JOSÉ", "josé", "jose", "Ñandú", "ñandú", "ÑANDÚ", "straße", "STRASSE", "İpek", "ipek", "Kelvin", "\u212Aelvin",
		"user_1", "userx1", "user%", "userabc", `dom\svc`, `DOM\SVC`, `dom\\svc`, "domsvc", `a\_b`, "a_b", "a%b",
		"a*b", "a?b", "a[b", "a]b", "[*]", "o'brien", "日本", "x😀y",
		// Embedded NUL: LIKE stops at it, so "bob" also matches these.
		"bob", "bob\x00", "BOB\x00evil", "bob\x01", "carol\x00x",
	}
	for i, name := range names {
		if err := s.Insert(ctx, Event{
			ID: "e" + string(rune('A'+i)), OccurredAt: from.Add(time.Hour), ReceivedAt: from.Add(time.Hour),
			InstanceID: []string{"i1", "i2"}[i%2], Engine: "sql_server", Category: "dml", Action: "SELECT",
			Principal: name, Success: true, Severity: "info", SessionID: "s", SequenceNo: uint64(i + 1), Raw: "{}",
		}); err != nil {
			t.Fatalf("insert %q: %v", name, err)
		}
	}
	ids := func(where string, args []any) []string {
		rows, err := s.db.Query(`SELECT id FROM audit_events `+where+` ORDER BY id`, args...)
		if err != nil {
			t.Fatalf("query %s: %v", where, err)
		}
		defer rows.Close()
		var out []string
		for rows.Next() {
			var id string
			if err := rows.Scan(&id); err != nil {
				t.Fatal(err)
			}
			out = append(out, id)
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
		return out
	}
	patterns := append(slices.Clone(names),
		"ali*", "ALI?E", "*", "?lice", "jos?", "JOS*", "*andú", "user?1", "user*", `dom\*`, "a[*]b", "a[?]b", "a[[]b", "[[]*]",
		"a%*", "a_?", "bo?", "bob*", "nobody", "bob\x00zzz", "carol", "\uFFFD")
	matched := 0
	for _, instance := range []string{"", "i1"} {
		for _, pattern := range patterns {
			if strings.TrimSpace(pattern) == "" {
				continue
			}
			oldWhere := `WHERE occurred_at >= ? AND occurred_at < ? AND principal LIKE ? ESCAPE '\'`
			oldArgs := []any{from.Format(timeLayout), to.Format(timeLayout), GlobToLike(pattern)}
			if instance != "" {
				oldWhere += " AND instance_id = ?"
				oldArgs = append(oldArgs, instance)
			}
			sc, err := s.principalScope(ctx, pattern, instance)
			if err != nil {
				t.Fatalf("scope %q: %v", pattern, err)
			}
			where, args := sc.conds(from, to)
			want, got := ids(oldWhere, oldArgs), ids(where, args)
			matched += len(want)
			if !slices.Equal(got, want) {
				t.Errorf("pattern %q instance %q: ids = %v, want %v", pattern, instance, got, want)
			}
		}
	}
	if matched == 0 {
		t.Fatal("the old predicate matched nothing; the comparison proves nothing")
	}
}

// The report index migration only adds indexes.
func TestReportIndexMigrationOnlyAddsIndexes(t *testing.T) {
	ms, err := loadMigrations()
	if err != nil {
		t.Fatal(err)
	}
	for _, m := range ms {
		if m.version != 27 {
			continue
		}
		var code []string
		for _, line := range strings.Split(m.sql, "\n") {
			if !strings.HasPrefix(strings.TrimSpace(line), "--") {
				code = append(code, line)
			}
		}
		for _, stmt := range strings.Split(strings.Join(code, "\n"), ";") {
			if stmt = strings.TrimSpace(stmt); stmt != "" && !strings.HasPrefix(stmt, "CREATE INDEX ") {
				t.Errorf("%s: statement %q is not CREATE INDEX", m.name, stmt)
			}
		}
		return
	}
	t.Fatal("migration 27 not found")
}
