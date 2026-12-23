package store_test

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// zonedDashboard seeds one login event per instant and builds the range in zone.
func zonedDashboard(t *testing.T, zone, rng, now string, events ...string) (*store.Store, store.Dashboard, *time.Location) {
	t.Helper()
	s, _ := openTemp(t)
	for i, at := range events {
		e := dashEvent(fmt.Sprintf("z%03d", i), "i1", "login", false, "sa", "h", instant(t, at), uint64(i+1))
		if err := s.Insert(context.Background(), e); err != nil {
			t.Fatalf("insert %s: %v", at, err)
		}
	}
	loc, err := time.LoadLocation(zone)
	if err != nil {
		t.Fatal(err)
	}
	d, err := s.Dashboard(context.Background(), store.DashboardParams{
		Range: rng, Now: instant(t, now), OnlineWindow: time.Minute, Location: loc,
	})
	if err != nil {
		t.Fatalf("dashboard %s: %v", rng, err)
	}
	return s, d, loc
}

// assertSeriesMatches checks that the buckets tile [From, To) and that every
// bucket, and the totals, equal what a drill-down over the same window returns.
func assertSeriesMatches(t *testing.T, s *store.Store, d store.Dashboard) {
	t.Helper()
	count := func(from, to time.Time) int64 {
		t.Helper()
		_, n, err := s.QueryEvents(context.Background(), store.EventFilter{From: from, To: to})
		if err != nil {
			t.Fatal(err)
		}
		return int64(n)
	}
	if !d.Series[0].Start.Equal(d.From) || !d.Series[len(d.Series)-1].End.Equal(d.To) {
		t.Errorf("series %v..%v, window %v..%v", d.Series[0].Start, d.Series[len(d.Series)-1].End, d.From, d.To)
	}
	var sum int64
	for i, p := range d.Series {
		if i > 0 && !p.Start.Equal(d.Series[i-1].End) {
			t.Errorf("series[%d] starts %v, previous ends %v", i, p.Start, d.Series[i-1].End)
		}
		if want := count(p.Start, p.End); p.Categories["login"] != want {
			t.Errorf("series[%d] %v..%v = %d, drill-down %d", i, p.Start, p.End, p.Categories["login"], want)
		}
		sum += p.Categories["login"]
	}
	if want := count(d.From, d.To); sum != want || d.Totals.Events != want {
		t.Errorf("series sum %d, total %d, drill-down %d", sum, d.Totals.Events, want)
	}
}

// bucketAt returns "start end count" in UTC of the bucket starting at start.
func bucketAt(d store.Dashboard, start time.Time) string {
	for _, p := range d.Series {
		if p.Start.Equal(start) {
			return fmt.Sprintf("%s %s %d", p.Start.UTC().Format(time.RFC3339), p.End.UTC().Format(time.RFC3339), p.Categories["login"])
		}
	}
	return "no bucket at " + start.UTC().Format(time.RFC3339)
}

func TestDashboardDayBucketsAreLocalDays(t *testing.T) {
	tests := []struct {
		name, zone, now string
		events          []string
		from, to        string
		buckets         []string // "start end count"
		previous        int64
	}{
		{"Tegucigalpa", "America/Tegucigalpa", "2026-02-10T10:30:00Z",
			[]string{"2025-12-13T05:59:59Z", "2025-12-13T06:00:00Z", "2026-01-12T05:59:59Z",
				"2026-02-10T05:59:59Z", "2026-02-10T06:00:00Z"},
			"2026-01-12T06:00:00Z", "2026-02-11T06:00:00Z",
			[]string{"2026-02-09T06:00:00Z 2026-02-10T06:00:00Z 1", "2026-02-10T06:00:00Z 2026-02-11T06:00:00Z 1"}, 2},
		{"New York spring forward", "America/New_York", "2026-03-10T12:00:00Z",
			// The previous window is 30 local days, not 30 days minus the lost hour.
			[]string{"2026-01-10T04:59:59Z", "2026-01-10T05:30:00Z", "2026-03-08T04:59:59Z",
				"2026-03-08T05:00:00Z", "2026-03-09T03:59:59Z", "2026-03-09T04:00:00Z"},
			"2026-02-09T05:00:00Z", "2026-03-11T04:00:00Z",
			[]string{"2026-03-07T05:00:00Z 2026-03-08T05:00:00Z 1", "2026-03-08T05:00:00Z 2026-03-09T04:00:00Z 2",
				"2026-03-09T04:00:00Z 2026-03-10T04:00:00Z 1"}, 1},
		{"New York fall back", "America/New_York", "2026-11-03T12:00:00Z",
			[]string{"2026-11-01T03:59:59Z", "2026-11-01T04:00:00Z", "2026-11-02T04:59:59Z", "2026-11-02T05:00:00Z"},
			"2026-10-05T04:00:00Z", "2026-11-04T05:00:00Z",
			[]string{"2026-10-31T04:00:00Z 2026-11-01T04:00:00Z 1", "2026-11-01T04:00:00Z 2026-11-02T05:00:00Z 2",
				"2026-11-02T05:00:00Z 2026-11-03T05:00:00Z 1"}, 0},
		{"Kolkata half hour", "Asia/Kolkata", "2026-02-10T10:30:00Z",
			[]string{"2026-02-09T18:29:59Z", "2026-02-09T18:30:00Z"},
			"2026-01-11T18:30:00Z", "2026-02-10T18:30:00Z",
			[]string{"2026-02-08T18:30:00Z 2026-02-09T18:30:00Z 1", "2026-02-09T18:30:00Z 2026-02-10T18:30:00Z 1"}, 0},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			s, d, _ := zonedDashboard(t, tc.zone, "30d", tc.now, tc.events...)
			if !d.From.Equal(instant(t, tc.from)) || !d.To.Equal(instant(t, tc.to)) || len(d.Series) != 30 || d.BucketSeconds != 86400 {
				t.Fatalf("window %v..%v, %d buckets of %d", d.From, d.To, len(d.Series), d.BucketSeconds)
			}
			for _, want := range tc.buckets {
				if got := bucketAt(d, instant(t, want[:20])); got != want {
					t.Errorf("bucket = %q, want %q", got, want)
				}
			}
			if d.Previous == nil || d.Previous.Events != tc.previous {
				t.Errorf("previous = %+v, want %d events", d.Previous, tc.previous)
			}
			assertSeriesMatches(t, s, d)
		})
	}
}

func TestDashboardSixHourBucketsFollowLocalClock(t *testing.T) {
	tests := []struct {
		name, zone, now string
		events          []string
		from, to        string
		buckets         []string
		previous        int64
	}{
		{"Tegucigalpa", "America/Tegucigalpa", "2026-02-10T10:30:00Z",
			[]string{"2026-02-10T05:59:59Z", "2026-02-10T06:00:00Z"},
			"2026-02-03T12:00:00Z", "2026-02-10T12:00:00Z",
			[]string{"2026-02-10T00:00:00Z 2026-02-10T06:00:00Z 1", "2026-02-10T06:00:00Z 2026-02-10T12:00:00Z 1"}, 0},
		{"New York spring forward", "America/New_York", "2026-03-10T12:00:00Z",
			// The previous window starts seven calendar days back: Feb 24 12:00 EST.
			[]string{"2026-02-24T16:59:59Z", "2026-02-24T17:00:00Z", "2026-03-08T05:00:00Z", "2026-03-08T09:59:59Z", "2026-03-08T10:00:00Z"},
			"2026-03-03T17:00:00Z", "2026-03-10T16:00:00Z",
			[]string{"2026-03-08T05:00:00Z 2026-03-08T10:00:00Z 2", "2026-03-08T10:00:00Z 2026-03-08T16:00:00Z 1"}, 1},
		{"New York fall back", "America/New_York", "2026-11-03T12:00:00Z",
			[]string{"2026-11-01T04:00:00Z", "2026-11-01T10:59:59Z", "2026-11-01T11:00:00Z"},
			"2026-10-27T16:00:00Z", "2026-11-03T17:00:00Z",
			[]string{"2026-11-01T04:00:00Z 2026-11-01T11:00:00Z 2", "2026-11-01T11:00:00Z 2026-11-01T17:00:00Z 1"}, 0},
		{"Kolkata half hour", "Asia/Kolkata", "2026-02-10T10:30:00Z",
			[]string{"2026-02-09T18:29:59Z", "2026-02-09T18:30:00Z"},
			"2026-02-03T12:30:00Z", "2026-02-10T12:30:00Z",
			[]string{"2026-02-09T12:30:00Z 2026-02-09T18:30:00Z 1", "2026-02-09T18:30:00Z 2026-02-10T00:30:00Z 1"}, 0},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			s, d, _ := zonedDashboard(t, tc.zone, "7d", tc.now, tc.events...)
			if !d.From.Equal(instant(t, tc.from)) || !d.To.Equal(instant(t, tc.to)) || len(d.Series) != 28 || d.BucketSeconds != 21600 {
				t.Fatalf("window %v..%v, %d buckets of %d", d.From, d.To, len(d.Series), d.BucketSeconds)
			}
			for _, want := range tc.buckets {
				if got := bucketAt(d, instant(t, want[:20])); got != want {
					t.Errorf("bucket = %q, want %q", got, want)
				}
			}
			if d.Previous == nil || d.Previous.Events != tc.previous {
				t.Errorf("previous = %+v, want %d events", d.Previous, tc.previous)
			}
			assertSeriesMatches(t, s, d)
		})
	}
}

func TestDashboardAllRangeBucketsAreWholeLocalDays(t *testing.T) {
	tests := []struct {
		name, zone, now string
		events          []string
		from, to        string
		days, buckets   int
	}{
		{"Tegucigalpa", "America/Tegucigalpa", "2026-02-10T10:30:00Z",
			[]string{"2026-02-01T05:59:59Z", "2026-02-10T06:00:00Z"},
			"2026-01-31T06:00:00Z", "2026-02-11T06:00:00Z", 1, 11},
		{"New York across DST, two-day buckets", "America/New_York", "2026-03-10T12:00:00Z",
			[]string{"2025-02-03T12:00:00Z", "2026-03-08T04:59:59Z", "2026-03-08T05:00:00Z", "2026-03-09T03:59:59Z", "2026-03-09T04:00:00Z"},
			"2025-02-03T05:00:00Z", "2026-03-11T04:00:00Z", 2, 200},
		{"Kolkata", "Asia/Kolkata", "2026-02-10T10:30:00Z",
			[]string{"2026-02-08T18:29:59Z", "2026-02-08T18:30:00Z"},
			"2026-02-07T18:30:00Z", "2026-02-10T18:30:00Z", 1, 3},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			s, d, loc := zonedDashboard(t, tc.zone, "all", tc.now, tc.events...)
			if !d.From.Equal(instant(t, tc.from)) || !d.To.Equal(instant(t, tc.to)) ||
				len(d.Series) != tc.buckets || d.BucketSeconds != tc.days*86400 {
				t.Fatalf("window %v..%v, %d buckets of %d", d.From, d.To, len(d.Series), d.BucketSeconds)
			}
			for i, p := range d.Series {
				if h, m, sec := p.Start.In(loc).Clock(); h != 0 || m != 0 || sec != 0 {
					t.Fatalf("series[%d] starts %v, want local midnight", i, p.Start.In(loc))
				}
				// The last bucket ends with the window.
				if want := p.Start.In(loc).AddDate(0, 0, tc.days); i < len(d.Series)-1 && !p.End.Equal(want) {
					t.Fatalf("series[%d] ends %v, want %v", i, p.End.In(loc), want)
				}
			}
			assertSeriesMatches(t, s, d)
		})
	}
}

// Buckets shorter than six hours keep their UTC alignment in every zone.
func TestDashboardShortBucketsAreUnchangedByZone(t *testing.T) {
	for _, zone := range []string{"America/New_York", "Asia/Kolkata"} {
		for _, rng := range []string{"1h", "24h"} {
			t.Run(zone+" "+rng, func(t *testing.T) {
				events := []string{"2026-03-08T06:59:59Z", "2026-03-08T07:00:00Z"}
				_, utc, _ := zonedDashboard(t, "UTC", rng, "2026-03-08T07:30:00Z", events...)
				s, d, _ := zonedDashboard(t, zone, rng, "2026-03-08T07:30:00Z", events...)
				if fmt.Sprint(d.Series) != fmt.Sprint(utc.Series) || !d.From.Equal(utc.From) || !d.To.Equal(utc.To) {
					t.Errorf("series differs from UTC:\n%v\n%v", d.Series, utc.Series)
				}
				assertSeriesMatches(t, s, d)
			})
		}
	}
}
