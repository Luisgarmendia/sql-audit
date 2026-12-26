package store

import (
	"context"
	"path/filepath"
	"testing"
	"time"
)

func TestCoverageCursorPersistsAcrossReopen(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "coverage.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	got, err := s.LoadCoverageCursor(ctx)
	if err != nil || got != (CoverageCursor{}) {
		t.Fatalf("initial cursor = %+v, %v; want zero", got, err)
	}
	want := CoverageCursor{IncidentID: "inc-2", EventID: "evt-9"}
	if err := s.SaveCoverageCursor(ctx, want); err != nil {
		t.Fatal(err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	s, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	got, err = s.LoadCoverageCursor(ctx)
	if err != nil || got != want {
		t.Fatalf("persisted cursor = %+v, %v; want %+v", got, err, want)
	}
	if err := s.SaveCoverageCursor(ctx, CoverageCursor{}); err != nil {
		t.Fatal(err)
	}
	if got, err := s.LoadCoverageCursor(ctx); err != nil || got != (CoverageCursor{}) {
		t.Fatalf("cleared cursor = %+v, %v; want zero", got, err)
	}
}

func TestCoverageWatermarkIsMonotonicAcrossReopen(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "watermark.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t0 := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	for _, tc := range []struct {
		name     string
		at, want time.Time
	}{
		{"first evaluation", t0, t0},
		{"clock moves backwards", t0.Add(-time.Hour), t0},
		{"clock moves forward", t0.Add(time.Minute), t0.Add(time.Minute)},
	} {
		got, err := s.AdvanceCoverageWatermark(ctx, tc.at)
		if err != nil || !got.Equal(tc.want) {
			t.Fatalf("%s: watermark = %v, %v; want %v", tc.name, got, err, tc.want)
		}
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	s, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	got, err := s.AdvanceCoverageWatermark(ctx, t0.Add(-2*time.Hour))
	if err != nil || !got.Equal(t0.Add(time.Minute)) {
		t.Fatalf("watermark after reopen and backwards clock = %v, %v; want %v", got, err, t0.Add(time.Minute))
	}
	got, err = s.AdvanceCoverageWatermark(ctx, t0.Add(2*time.Minute))
	if err != nil || !got.Equal(t0.Add(2*time.Minute)) {
		t.Fatalf("watermark after forward clock = %v, %v; want %v", got, err, t0.Add(2*time.Minute))
	}
}
