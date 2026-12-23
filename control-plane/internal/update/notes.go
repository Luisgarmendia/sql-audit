package update

import (
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/sqlaudit/control-plane/internal/version"
)

// MaxNotesBytes bounds the notes of latest.json, so the descriptor stays far
// below the 1 MiB that shipped clients accept.
const MaxNotesBytes = 64 << 10

const compareURL = "https://github.com/Luisgarmendia/sql-audit/compare/"

// Release is the notes of one version. Item text keeps its **bold** and `code`
// marks for the client to render.
type Release struct {
	Version string      `json:"version"`
	Date    string      `json:"date"`
	Groups  []NoteGroup `json:"groups"`
}

// NoteGroup is one titled list of a release.
type NoteGroup struct {
	Title string   `json:"title"`
	Items []string `json:"items"`
}

// embeddedChangelog is a copy of the repository's CHANGELOG.md (go:embed cannot
// reach outside the module); a test and the release workflow keep them equal.
//
//go:embed CHANGELOG.md
var embeddedChangelog []byte

var embeddedReleases = sync.OnceValue(func() []Release {
	releases, _ := ParseChangelog(embeddedChangelog) // the tests parse it
	return releases
})

// InstalledNotes returns the notes built into this binary for current, or nil.
func InstalledNotes(current string) *Release {
	for _, r := range embeddedReleases() {
		if r.Version == strings.TrimPrefix(current, "v") {
			return &r
		}
	}
	return nil
}

var (
	versionHeading = regexp.MustCompile(`^## \[(\d+\.\d+\.\d+)\] - (\d{4}-\d{2}-\d{2})$`)
	groupTitles    = []string{"Novedades", "Mejoras", "Correcciones", "Antes de actualizar"}
)

const unreleasedHeading = "## [Sin publicar]"

// ParseChangelog strictly parses CHANGELOG.md into its published releases,
// newest first. The optional "Sin publicar" section is checked and left out.
func ParseChangelog(data []byte) ([]Release, error) {
	var (
		sections []Release
		cur      *Release
		group    *NoteGroup
		inItem   bool
	)
	for i, line := range strings.Split(string(data), "\n") {
		line = strings.TrimRight(line, " \t\r")
		fail := func(format string, args ...any) ([]Release, error) {
			return nil, fmt.Errorf("changelog line %d: %s", i+1, fmt.Sprintf(format, args...))
		}
		switch {
		case line == "":
			inItem = false
		case line == unreleasedHeading:
			if len(sections) > 0 {
				return fail("%q must be the first section", line)
			}
			sections = append(sections, Release{})
			cur, group, inItem = &sections[0], nil, false
		case strings.HasPrefix(line, "## "):
			m := versionHeading.FindStringSubmatch(line)
			if m == nil {
				return fail("heading %q is not \"## [X.Y.Z] - YYYY-MM-DD\"", line)
			}
			if _, err := time.Parse(time.DateOnly, m[2]); err != nil {
				return fail("invalid date %q", m[2])
			}
			if cur != nil && cur.Version != "" && !version.StrictlyNewer(cur.Version, m[1]) {
				return fail("versions must be unique and newest first")
			}
			sections = append(sections, Release{Version: m[1], Date: m[2]})
			cur, group, inItem = &sections[len(sections)-1], nil, false
		case cur == nil:
			if strings.HasPrefix(line, "#") && !strings.HasPrefix(line, "# ") {
				return fail("heading %q before the first section", line)
			}
		case strings.HasPrefix(line, "### "):
			title := strings.TrimPrefix(line, "### ")
			if !slices.Contains(groupTitles, title) {
				return fail("unknown group %q (use %s)", title, strings.Join(groupTitles, ", "))
			}
			if slices.ContainsFunc(cur.Groups, func(g NoteGroup) bool { return g.Title == title }) {
				return fail("repeated group %q", title)
			}
			cur.Groups = append(cur.Groups, NoteGroup{Title: title})
			group, inItem = &cur.Groups[len(cur.Groups)-1], false
		case strings.HasPrefix(line, "- "):
			if group == nil {
				return fail("item outside a group")
			}
			group.Items = append(group.Items, strings.TrimSpace(line[2:]))
			inItem = true
		case strings.HasPrefix(strings.TrimLeft(line, " \t"), "- "):
			return fail("nested list is not supported")
		case inItem && strings.HasPrefix(line, "  "):
			group.Items[len(group.Items)-1] += " " + strings.TrimSpace(line)
		default:
			return fail("unexpected line %q", line)
		}
	}

	var releases []Release
	for _, s := range sections {
		for _, g := range s.Groups {
			if len(g.Items) == 0 {
				return nil, fmt.Errorf("changelog: group %q of %q has no items", g.Title, s.Version)
			}
		}
		if s.Version == "" {
			continue
		}
		if len(s.Groups) == 0 {
			return nil, fmt.Errorf("changelog: section %s is empty", s.Version)
		}
		raw, err := json.Marshal([]Release{s})
		if err != nil {
			return nil, fmt.Errorf("changelog: encode %s: %w", s.Version, err)
		}
		if len(raw) > MaxNotesBytes {
			return nil, fmt.Errorf("changelog: section %s is too large (%d bytes, limit %d)", s.Version, len(raw), MaxNotesBytes)
		}
		releases = append(releases, s)
	}
	if len(releases) == 0 {
		return nil, errors.New("changelog: no version sections")
	}
	return releases, nil
}

// sectionIndex locates v in releases.
func sectionIndex(releases []Release, v string) (int, error) {
	i := slices.IndexFunc(releases, func(r Release) bool { return r.Version == v })
	if i < 0 {
		return 0, fmt.Errorf("changelog: no section for version %s", v)
	}
	return i, nil
}

// MarshalNotes renders the notes published with release v: v and as many older
// versions as fit in MaxNotesBytes, newest first.
func MarshalNotes(releases []Release, v string) (json.RawMessage, error) {
	i, err := sectionIndex(releases, v)
	if err != nil {
		return nil, err
	}
	recent := releases[i:]
	for {
		raw, err := json.Marshal(recent)
		if err != nil {
			return nil, fmt.Errorf("changelog: encode notes: %w", err)
		}
		if len(raw) <= MaxNotesBytes {
			return raw, nil
		}
		recent = recent[:len(recent)-1]
	}
}

// ReleaseBody is the GitHub release body of v: its section and, when previous
// (the preceding tag) is given, the compare link.
func ReleaseBody(releases []Release, v, previous string) (string, error) {
	i, err := sectionIndex(releases, v)
	if err != nil {
		return "", err
	}
	var b strings.Builder
	for n, g := range releases[i].Groups {
		if n > 0 {
			b.WriteString("\n")
		}
		fmt.Fprintf(&b, "### %s\n\n", g.Title)
		for _, item := range g.Items {
			fmt.Fprintf(&b, "- %s\n", item)
		}
	}
	if previous != "" {
		fmt.Fprintf(&b, "\n**Cambios completos**: %s%s...v%s\n", compareURL, previous, v)
	}
	return b.String(), nil
}

// decodeNotes reads the notes of a verified descriptor. Notes never block an
// update: anything missing, oversized or malformed yields none. Titles are not
// restricted, so a newer release may add groups.
func decodeNotes(raw json.RawMessage) []Release {
	if len(raw) > MaxNotesBytes {
		return nil
	}
	var releases []Release
	if err := json.Unmarshal(raw, &releases); err != nil {
		return nil
	}
	for _, r := range releases {
		if _, err := time.Parse(time.DateOnly, r.Date); err != nil || !version.StrictlyNewer(r.Version, "0.0.0") || len(r.Groups) == 0 {
			return nil
		}
		for _, g := range r.Groups {
			if g.Title == "" || len(g.Items) == 0 || slices.Contains(g.Items, "") {
				return nil
			}
		}
	}
	slices.SortStableFunc(releases, func(a, b Release) int {
		switch {
		case version.StrictlyNewer(a.Version, b.Version):
			return -1
		case version.StrictlyNewer(b.Version, a.Version):
			return 1
		}
		return 0
	})
	return releases
}
