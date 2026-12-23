package reports

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"strings"
	"testing"
	"time"
)

func TestOffsetPeriods(t *testing.T) {
	now := time.Date(2026, 7, 1, 12, 0, 0, 0, time.UTC)
	from, to := OffsetSpan(now)
	if !from.Equal(time.Date(2000, 1, 1, 0, 0, 0, 0, time.UTC)) || !to.Equal(time.Date(2029, 1, 1, 0, 0, 0, 0, time.UTC)) {
		t.Fatalf("span = %s to %s", from, to)
	}
	type p struct {
		from   string
		offset int
		abbr   string
	}
	for zone, want := range map[string][]p{
		"America/Tegucigalpa": {
			{"2000-01-01T00:00:00Z", -21600, "CST"},
			{"2006-05-07T06:00:00Z", -18000, "CDT"},
			{"2006-08-07T05:00:00Z", -21600, "CST"},
		},
		"Asia/Kolkata":        {{"2000-01-01T00:00:00Z", 19800, "IST"}},
		"UTC":                 {{"2000-01-01T00:00:00Z", 0, "UTC"}},
		"America/New_York":    {{"2026-03-08T07:00:00Z", -14400, "EDT"}, {"2026-11-01T06:00:00Z", -18000, "EST"}},
		"Australia/Lord_Howe": {{"2026-04-04T15:00:00Z", 37800, "+1030"}, {"2026-10-03T15:30:00Z", 39600, "+11"}},
	} {
		t.Run(zone, func(t *testing.T) {
			loc, _, err := Location(zone)
			if err != nil {
				t.Fatal(err)
			}
			got := OffsetPeriods(loc, from, to)
			var all []p
			for _, g := range got {
				all = append(all, p{g.From.Format(time.RFC3339), g.OffsetSeconds, g.Abbreviation})
			}
			// Zones with a full list match it exactly; DST zones contain the wanted entries.
			if zone == "America/New_York" || zone == "Australia/Lord_Howe" {
				for _, w := range want {
					found := false
					for _, g := range all {
						found = found || g == w
					}
					if !found {
						t.Errorf("missing period %+v in %+v", w, all)
					}
				}
				// Two changes a year over 29 years, plus the first period.
				if len(all) != 59 {
					t.Errorf("periods = %d, want 59", len(all))
				}
			} else if len(all) != len(want) {
				t.Fatalf("periods = %+v, want %+v", all, want)
			} else {
				for i := range want {
					if all[i] != want[i] {
						t.Errorf("period %d = %+v, want %+v", i, all[i], want[i])
					}
				}
			}
			// Complete and ordered: the periods give the zone's offset at any instant.
			i := 0
			for at := from; at.Before(to); at = at.Add(5*time.Hour + 17*time.Minute) {
				for i+1 < len(got) && !at.Before(got[i+1].From) {
					i++
				}
				if _, offset := at.In(loc).Zone(); offset != got[i].OffsetSeconds {
					t.Fatalf("offset at %s = %d, periods say %d", at, offset, got[i].OffsetSeconds)
				}
			}
		})
	}
}

type zoneStore struct {
	name string
	err  error
}

func (z zoneStore) LoadTimeZone(context.Context) (string, error) { return z.name, z.err }

func TestPlatformLocation(t *testing.T) {
	for name, c := range map[string]struct {
		st       zoneStore
		want     string
		warn     bool
		wantsErr bool
	}{
		"unset":      {zoneStore{}, DefaultTimezone, false, false},
		"stored":     {zoneStore{name: "Asia/Kolkata"}, "Asia/Kolkata", false, false},
		"invalid":    {zoneStore{name: "Mars/Olympus"}, DefaultTimezone, true, false},
		"host zone":  {zoneStore{name: "Local"}, DefaultTimezone, true, false},
		"read error": {zoneStore{err: errors.New("boom")}, DefaultTimezone, false, true},
	} {
		t.Run(name, func(t *testing.T) {
			var logs bytes.Buffer
			loc, zone, err := PlatformLocation(context.Background(), c.st, slog.New(slog.NewTextHandler(&logs, nil)))
			if (err != nil) != c.wantsErr {
				t.Fatalf("err = %v", err)
			}
			if zone != c.want || loc == nil || loc.String() != c.want {
				t.Fatalf("zone = %q %v, want %q", zone, loc, c.want)
			}
			if got := strings.Contains(logs.String(), "level=WARN"); got != c.warn {
				t.Fatalf("warned = %v, logs %s", got, logs.String())
			}
		})
	}
}
