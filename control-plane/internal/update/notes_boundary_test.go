package update

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestNotesExactlyAtTheBound(t *testing.T) {
	changelog := func(item string) []byte {
		return []byte("## [0.2.0] - 2026-05-02\n\n### Mejoras\n\n- " + item + "\n")
	}
	base, err := json.Marshal([]Release{{Version: "0.2.0", Date: "2026-05-02",
		Groups: []NoteGroup{{Title: "Mejoras", Items: []string{""}}}}})
	if err != nil {
		t.Fatal(err)
	}
	item := strings.Repeat("x", MaxNotesBytes-len(base))

	releases, err := ParseChangelog(changelog(item))
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	raw, err := MarshalNotes(releases, "0.2.0")
	if err != nil || len(raw) != MaxNotesBytes {
		t.Fatalf("marshal: %d bytes, %v; want %d", len(raw), err, MaxNotesBytes)
	}
	if got := decodeNotes(raw); len(got) != 1 {
		t.Fatalf("decoded %d releases, want 1", len(got))
	}

	if _, err := ParseChangelog(changelog(item + "x")); err == nil || !strings.Contains(err.Error(), "too large") {
		t.Fatalf("one byte over: err = %v, want too large", err)
	}
}
