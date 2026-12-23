package store_test

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func instant(t *testing.T, v string) time.Time {
	t.Helper()
	out, err := time.Parse(time.RFC3339, v)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

func bucketStrings(points []store.ReportSeriesPoint) []string {
	out := []string{}
	for _, p := range points {
		out = append(out, fmt.Sprintf("%s %s %d", p.Start.Format(time.RFC3339), p.End.Format(time.RFC3339), p.Total))
	}
	return out
}

func TestReportBucketsFollowZone(t *testing.T) {
	tests := []struct {
		name, zone string
		events     []string
		day, hour  []string
	}{
		{"fall back day has 25 hours and two 01:00 buckets", "America/New_York",
			[]string{"2026-11-01T05:30:00Z", "2026-11-01T06:30:00Z", "2026-11-02T04:30:00Z", "2026-11-02T05:00:00Z"},
			[]string{"2026-11-01T00:00:00-04:00 2026-11-02T00:00:00-05:00 3", "2026-11-02T00:00:00-05:00 2026-11-03T00:00:00-05:00 1"},
			[]string{"2026-11-01T01:00:00-04:00 2026-11-01T01:00:00-05:00 1", "2026-11-01T01:00:00-05:00 2026-11-01T02:00:00-05:00 1",
				"2026-11-01T23:00:00-05:00 2026-11-02T00:00:00-05:00 1", "2026-11-02T00:00:00-05:00 2026-11-02T01:00:00-05:00 1"}},
		{"spring forward day has 23 hours", "America/New_York",
			[]string{"2026-03-08T06:59:00Z", "2026-03-08T07:00:00Z"},
			[]string{"2026-03-08T00:00:00-05:00 2026-03-09T00:00:00-04:00 2"},
			[]string{"2026-03-08T01:00:00-05:00 2026-03-08T03:00:00-04:00 1", "2026-03-08T03:00:00-04:00 2026-03-08T04:00:00-04:00 1"}},
		{"half hour zone", "Asia/Kolkata",
			[]string{"2026-02-01T18:15:00Z", "2026-02-01T18:45:00Z"},
			[]string{"2026-02-01T00:00:00+05:30 2026-02-02T00:00:00+05:30 1", "2026-02-02T00:00:00+05:30 2026-02-03T00:00:00+05:30 1"},
			[]string{"2026-02-01T23:00:00+05:30 2026-02-02T00:00:00+05:30 1", "2026-02-02T00:00:00+05:30 2026-02-02T01:00:00+05:30 1"}},
		{"half hour DST shift", "Australia/Lord_Howe",
			[]string{"2026-04-04T15:10:00Z"},
			[]string{"2026-04-05T00:00:00+11:00 2026-04-06T00:00:00+10:30 1"},
			[]string{"2026-04-05T01:30:00+10:30 2026-04-05T02:00:00+10:30 1"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			s, _ := openTemp(t)
			loc, err := time.LoadLocation(tt.zone)
			if err != nil {
				t.Fatal(err)
			}
			for i, at := range tt.events {
				reportEvent(t, s, fmt.Sprint("z", i), instant(t, at), "i1", "alice", "dml", "SELECT", true, "", "", "", "")
			}
			rep, err := s.ReportInstance(context.Background(), store.ReportInstanceParams{
				From: instant(t, "2026-01-01T00:00:00Z"), To: instant(t, "2026-12-01T00:00:00Z"), Location: loc,
			})
			if err != nil {
				t.Fatal(err)
			}
			if got := bucketStrings(rep.Trends.Day); fmt.Sprint(got) != fmt.Sprint(tt.day) {
				t.Errorf("day = %q, want %q", got, tt.day)
			}
			if got := bucketStrings(rep.Trends.Hour); fmt.Sprint(got) != fmt.Sprint(tt.hour) {
				t.Errorf("hour = %q, want %q", got, tt.hour)
			}
		})
	}
}

func TestReportExplicitPreviousWindow(t *testing.T) {
	s := seedReportEvents(t)
	rep, err := s.ReportPrincipal(context.Background(), store.ReportPrincipalParams{
		Principal: "alice", From: instant(t, "2026-02-02T00:00:00Z"), To: instant(t, "2026-02-05T00:00:00Z"),
		PreviousFrom: instant(t, "2026-01-01T00:00:00Z"), PreviousTo: instant(t, "2026-01-02T00:00:00Z"),
	})
	if err != nil {
		t.Fatal(err)
	}
	// Only "old" (Jan 1) falls in the given window.
	if rep.Trends.Previous.Total != 1 || rep.Trends.ChangePercent["total"] == nil || *rep.Trends.ChangePercent["total"] != 400 {
		t.Fatalf("previous = %+v change %v", rep.Trends.Previous, rep.Trends.ChangePercent["total"])
	}
}

func TestReportByInstanceTotal(t *testing.T) {
	s, _ := openTemp(t)
	at := instant(t, "2026-02-01T09:00:00Z")
	params := store.ReportPrincipalParams{Principal: "alice", From: at, To: at.Add(time.Hour)}
	for i := 0; i < store.ReportByInstanceLimit; i++ {
		reportEvent(t, s, fmt.Sprint("e", i), at, fmt.Sprintf("i%03d", i), "alice", "dml", "SELECT", true, "", "", "", "")
	}
	rep, err := s.ReportPrincipal(context.Background(), params)
	if err != nil {
		t.Fatal(err)
	}
	if rep.ByInstanceTotal != 100 || len(rep.ByInstance) != 100 {
		t.Fatalf("at the limit: total %d rows %d", rep.ByInstanceTotal, len(rep.ByInstance))
	}
	reportEvent(t, s, "extra", at, "z", "alice", "dml", "SELECT", true, "", "", "", "")
	if rep, err = s.ReportPrincipal(context.Background(), params); err != nil {
		t.Fatal(err)
	}
	if rep.ByInstanceTotal != 101 || len(rep.ByInstance) != 100 {
		t.Fatalf("over the limit: total %d rows %d", rep.ByInstanceTotal, len(rep.ByInstance))
	}
}
