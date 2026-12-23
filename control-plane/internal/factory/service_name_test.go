package factory

import (
	"os"
	"regexp"
	"strings"
	"testing"
)

// readSuffixCases loads the table shared with the Rust agent.
func readSuffixCases(t *testing.T) [][2]string {
	t.Helper()
	raw, err := os.ReadFile("testdata/service_suffix_cases.tsv")
	if err != nil {
		t.Fatal(err)
	}
	var cases [][2]string
	for _, line := range strings.Split(strings.ReplaceAll(string(raw), "\r\n", "\n"), "\n") {
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		id, want, ok := strings.Cut(line, "\t")
		if !ok {
			t.Fatalf("bad case line %q", line)
		}
		cases = append(cases, [2]string{id, want})
	}
	if len(cases) < 8 {
		t.Fatalf("only %d shared cases", len(cases))
	}
	return cases
}

func TestServiceSuffixSharedTable(t *testing.T) {
	for _, c := range readSuffixCases(t) {
		got, err := ServiceSuffix(c[0])
		if err != nil || got != c[1] {
			t.Errorf("ServiceSuffix(%q) = %q, %v; want %q", c[0], got, err, c[1])
		}
	}
}

func TestServiceSuffixIsSafeBoundedAndDeterministic(t *testing.T) {
	safe := regexp.MustCompile(`^[a-z0-9_-]+$`)
	ids := []string{
		"sql-01", "SQL-01", "Sql-01", "sql.01", "sql_01", "a.b", "a_b", "a b",
		strings.Repeat("x", 31), strings.Repeat("x", 32), strings.Repeat("x", 33),
		strings.Repeat("x", 64) + "1", strings.Repeat("x", 64) + "2", "ñandú-1", "ñandú_1",
	}
	seen := map[string]string{}
	for _, id := range ids {
		got, err := ServiceSuffix(id)
		if err != nil {
			t.Fatalf("ServiceSuffix(%q): %v", id, err)
		}
		if !safe.MatchString(got) || len(got) > maxServiceSuffixLen {
			t.Errorf("ServiceSuffix(%q) = %q: unsafe or longer than %d", id, got, maxServiceSuffixLen)
		}
		if again, _ := ServiceSuffix(id); again != got {
			t.Errorf("ServiceSuffix(%q) not deterministic: %q vs %q", id, got, again)
		}
		// Windows service names and NTFS paths are case-insensitive: distinct
		// ids must never share a suffix.
		if other, dup := seen[got]; dup {
			t.Errorf("ids %q and %q share suffix %q", other, id, got)
		}
		seen[got] = id
	}
}

func TestServiceSuffixKeepsPlainIDsReadable(t *testing.T) {
	got, err := ServiceSuffix("sql-01")
	if err != nil || got != "sql-01" {
		t.Fatalf("got %q, %v", got, err)
	}
}

func TestServiceSuffixRejectsEmptyID(t *testing.T) {
	if got, err := ServiceSuffix(""); err == nil || got != "" {
		t.Fatalf("ServiceSuffix(\"\") = %q, %v; want an error", got, err)
	}
}
