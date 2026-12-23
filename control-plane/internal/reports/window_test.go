package reports

import (
	"testing"
	"time"
)

func utc(t *testing.T, v string) time.Time {
	t.Helper()
	out, err := time.Parse(time.RFC3339, v)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func TestResolveWindowPresets(t *testing.T) {
	tests := []struct {
		name, preset, tz, now, from, to, prevFrom, prevTo, zone string
	}{
		{"default zone today", "today", "", "2026-03-09T16:00:00Z",
			"2026-03-09T06:00:00Z", "2026-03-09T16:00:00Z", "2026-03-08T06:00:00Z", "2026-03-08T16:00:00Z", "America/Mexico_City"},
		{"today after a spring forward day", "today", "America/New_York", "2026-03-09T16:00:00Z",
			"2026-03-09T04:00:00Z", "2026-03-09T16:00:00Z", "2026-03-08T05:00:00Z", "2026-03-08T16:00:00Z", "America/New_York"},
		{"7d across DST", "7d", "America/New_York", "2026-03-09T16:00:00Z",
			"2026-03-03T05:00:00Z", "2026-03-09T16:00:00Z", "2026-02-24T05:00:00Z", "2026-03-02T17:00:00Z", "America/New_York"},
		{"30d across DST", "30d", "America/New_York", "2026-03-09T16:00:00Z",
			"2026-02-08T05:00:00Z", "2026-03-09T16:00:00Z", "2026-01-09T05:00:00Z", "2026-02-07T17:00:00Z", "America/New_York"},
		{"half hour zone", "today", "Asia/Kolkata", "2026-03-09T16:00:00Z",
			"2026-03-08T18:30:00Z", "2026-03-09T16:00:00Z", "2026-03-07T18:30:00Z", "2026-03-08T16:00:00Z", "Asia/Kolkata"},
		{"skipped local midnight", "today", "America/Santiago", "2026-09-06T15:00:00Z",
			"2026-09-06T04:00:00Z", "2026-09-06T15:00:00Z", "2026-09-05T04:00:00Z", "2026-09-05T16:00:00Z", "America/Santiago"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			w, err := ResolveWindow(tt.preset, "", "", tt.tz, func() time.Time { return utc(t, tt.now) })
			if err != nil {
				t.Fatalf("ResolveWindow: %v", err)
			}
			got := []time.Time{w.Current.From, w.Current.To, w.Previous.From, w.Previous.To}
			for i, want := range []string{tt.from, tt.to, tt.prevFrom, tt.prevTo} {
				if !got[i].Equal(utc(t, want)) {
					t.Errorf("bound %d = %v, want %s", i, got[i].UTC(), want)
				}
			}
			if w.Zone != tt.zone || w.Location.String() != tt.zone || w.Preset != tt.preset {
				t.Errorf("zone/preset = %q %q %q", w.Zone, w.Location, w.Preset)
			}
		})
	}
}

func TestResolveWindowExplicitAndErrors(t *testing.T) {
	noClock := func() time.Time { t.Fatal("clock read for from/to"); return time.Time{} }
	w, err := ResolveWindow("", "2026-02-02", "2026-02-03", "Asia/Kolkata", noClock)
	if err != nil {
		t.Fatal(err)
	}
	// from/to keep their UTC meaning and same-length previous window.
	if !w.Current.From.Equal(utc(t, "2026-02-02T00:00:00Z")) || !w.Current.To.Equal(utc(t, "2026-02-04T00:00:00Z")) ||
		!w.Previous.From.Equal(utc(t, "2026-01-31T00:00:00Z")) || !w.Previous.To.Equal(w.Current.From) || w.Preset != "" {
		t.Fatalf("window = %+v", w)
	}
	for _, tt := range []struct{ name, preset, from, to, tz, want string }{
		{"range with from", "today", "2026-02-01", "", "", "range cannot be combined with from or to"},
		{"range with to", "7d", "", "2026-02-01", "", "range cannot be combined with from or to"},
		{"unknown range", "90d", "", "", "", "range must be one of today, 7d, 30d"},
		{"bad zone", "today", "", "", "Mars/Olympus", "timezone must be a valid IANA time zone"},
		{"host zone is not IANA", "today", "", "", "Local", "timezone must be a valid IANA time zone"},
		{"no bounds", "", "", "", "", "from is required"},
	} {
		t.Run(tt.name, func(t *testing.T) {
			_, err := ResolveWindow(tt.preset, tt.from, tt.to, tt.tz, time.Now)
			if err == nil || err.Error() != tt.want {
				t.Fatalf("error = %v, want %q", err, tt.want)
			}
		})
	}
}
