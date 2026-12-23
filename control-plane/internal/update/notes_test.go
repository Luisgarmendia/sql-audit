package update

import (
	"bytes"
	"os"
	"reflect"
	"slices"
	"strings"
	"testing"
)

const sampleChangelog = `# Novedades de SQL Audit

Texto libre.

## [Sin publicar]

## [0.2.0] - 2026-05-02

### Novedades

- Informes con **exportación** en ` + "`PDF`" + `.
- Un punto largo
  que sigue abajo.

### Antes de actualizar

- Haga una copia de seguridad.

## [0.1.0] - 2026-04-01

### Correcciones

- Algo arreglado.
`

func TestParseChangelog(t *testing.T) {
	want := []Release{
		{Version: "0.2.0", Date: "2026-05-02", Groups: []NoteGroup{
			{Title: "Novedades", Items: []string{"Informes con **exportación** en `PDF`.", "Un punto largo que sigue abajo."}},
			{Title: "Antes de actualizar", Items: []string{"Haga una copia de seguridad."}},
		}},
		{Version: "0.1.0", Date: "2026-04-01", Groups: []NoteGroup{{Title: "Correcciones", Items: []string{"Algo arreglado."}}}},
	}
	for name, src := range map[string]string{"lf": sampleChangelog, "crlf": strings.ReplaceAll(sampleChangelog, "\n", "\r\n")} {
		got, err := ParseChangelog([]byte(src))
		if err != nil || !reflect.DeepEqual(got, want) {
			t.Errorf("%s: got %+v, %v", name, got, err)
		}
	}
}

func TestParseChangelogRejects(t *testing.T) {
	const head = "# T\n\n## [0.2.0] - 2026-05-02\n\n### Mejoras\n\n- a\n"
	tests := map[string]struct{ src, want string }{
		"no versions":       {"# T\n", "no version sections"},
		"bad heading":       {"## 0.2.0 - 2026-05-02\n", "heading"},
		"bad date":          {"## [0.2.0] - 2026-13-02\n\n### Mejoras\n\n- a\n", "date"},
		"empty section":     {"## [0.2.0] - 2026-05-02\n\n## [0.1.0] - 2026-05-01\n\n### Mejoras\n\n- a\n", "0.2.0 is empty"},
		"empty last":        {"## [0.2.0] - 2026-05-02\n", "0.2.0 is empty"},
		"empty group":       {head + "\n### Correcciones\n", "has no items"},
		"unknown group":     {head + "\n### Cambios\n\n- b\n", "unknown group"},
		"repeated group":    {head + "\n### Mejoras\n\n- b\n", "repeated group"},
		"item out of group": {"## [0.2.0] - 2026-05-02\n\n- a\n", "outside a group"},
		"loose text":        {head + "\ntexto suelto\n", "unexpected line"},
		"nested list":       {head + "  - b\n", "nested list"},
		"empty item":        {head + "- \n", "unexpected line"},
		"order":             {head + "\n## [0.3.0] - 2026-05-03\n\n### Mejoras\n\n- a\n", "newest first"},
		"duplicate":         {head + "\n## [0.2.0] - 2026-05-02\n\n### Mejoras\n\n- a\n", "newest first"},
		"late unreleased":   {head + "\n## [Sin publicar]\n", "first section"},
		"heading preamble":  {"##[0.3.0]\n" + head, "heading"},
		"oversized section": {head + "- " + strings.Repeat("x", MaxNotesBytes) + "\n", "too large"},
	}
	for name, tc := range tests {
		t.Run(name, func(t *testing.T) {
			got, err := ParseChangelog([]byte(tc.src))
			if err == nil || !strings.Contains(err.Error(), tc.want) || got != nil {
				t.Fatalf("got %v, %v; want error containing %q", got, err, tc.want)
			}
		})
	}
}

// The build embeds a copy because go:embed cannot reach the repository root.
func TestEmbeddedChangelogMatchesRoot(t *testing.T) {
	root, err := os.ReadFile("../../../CHANGELOG.md")
	if err != nil {
		t.Fatal(err)
	}
	lf := func(b []byte) []byte { return bytes.ReplaceAll(b, []byte("\r\n"), []byte("\n")) }
	if !bytes.Equal(lf(root), lf(embeddedChangelog)) {
		t.Fatal("copy CHANGELOG.md to control-plane/internal/update/CHANGELOG.md")
	}
}

func TestInstalledNotes(t *testing.T) {
	releases, err := ParseChangelog(embeddedChangelog)
	if err != nil {
		t.Fatal(err)
	}
	var versions []string
	for _, r := range releases {
		versions = append(versions, r.Version)
	}
	for _, v := range []string{"0.1.39", "0.1.40", "0.1.41", "0.1.42"} {
		if !slices.Contains(versions, v) {
			t.Errorf("no notes for %s", v)
		}
	}
	got := InstalledNotes("v0.1.42")
	if got == nil || got.Version != "0.1.42" || !slices.ContainsFunc(got.Groups, func(g NoteGroup) bool { return g.Title == "Antes de actualizar" }) {
		t.Errorf("0.1.42 notes = %+v", got)
	}
	for _, v := range []string{"dev", "", "9.9.9"} {
		if got := InstalledNotes(v); got != nil {
			t.Errorf("InstalledNotes(%q) = %+v, want none", v, got)
		}
	}
}

func TestMarshalNotesKeepsNewestWithinBound(t *testing.T) {
	item := strings.Repeat("x", MaxNotesBytes/3)
	var releases []Release
	for _, v := range []string{"0.4.0", "0.3.0", "0.2.0", "0.1.0"} {
		releases = append(releases, Release{Version: v, Date: "2026-05-01", Groups: []NoteGroup{{Title: "Mejoras", Items: []string{item}}}})
	}
	// Versions above the released one are left out; the oldest drop first.
	raw, err := MarshalNotes(releases, "0.3.0")
	if err != nil || len(raw) > MaxNotesBytes {
		t.Fatalf("len %d, err %v", len(raw), err)
	}
	got := decodeNotes(raw)
	if len(got) != 2 || got[0].Version != "0.3.0" || got[1].Version != "0.2.0" {
		t.Fatalf("got %d releases", len(got))
	}
	if _, err := MarshalNotes(releases, "0.5.0"); err == nil {
		t.Fatal("a version without a section must fail")
	}
}

func TestReleaseBody(t *testing.T) {
	releases, err := ParseChangelog([]byte(sampleChangelog))
	if err != nil {
		t.Fatal(err)
	}
	got, err := ReleaseBody(releases, "0.2.0", "v0.1.0")
	want := "### Novedades\n\n- Informes con **exportación** en `PDF`.\n- Un punto largo que sigue abajo.\n\n" +
		"### Antes de actualizar\n\n- Haga una copia de seguridad.\n\n" +
		"**Cambios completos**: https://github.com/Luisgarmendia/sql-audit/compare/v0.1.0...v0.2.0\n"
	if err != nil || got != want {
		t.Fatalf("got %q, %v", got, err)
	}
	if got, err = ReleaseBody(releases, "0.1.0", ""); err != nil || strings.Contains(got, "compare") {
		t.Fatalf("without previous tag: %q, %v", got, err)
	}
	if _, err = ReleaseBody(releases, "0.3.0", "v0.2.0"); err == nil || !strings.Contains(err.Error(), "no section for version 0.3.0") {
		t.Fatalf("err = %v", err)
	}
}
