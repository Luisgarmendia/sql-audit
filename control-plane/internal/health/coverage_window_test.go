package health_test

import (
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/store"
)

func coverageWithLimits(oldestAgo, newestAgo time.Duration, totalBytes, maxFileSize, maxRollover int64) store.AuditHealth {
	return with(func(a *store.AuditHealth) {
		a.OldestFileUnixMs = ptr(evalNow.Add(-oldestAgo).UnixMilli())
		a.NewestEventAt = ptr(evalNow.Add(-newestAgo))
		a.TotalFileBytes = ptr(totalBytes)
		a.MaxFileSizeBytes = ptr(maxFileSize)
		a.MaxRolloverFiles = ptr(maxRollover)
	})
}

func TestCoverageWindowUsesRetentionRate(t *testing.T) {
	// One tiny live file: retention capacity is 12.8 GB, so the estimated
	// window is days, not the 10 s since the file was created.
	tiny := coverageWithLimits(10*time.Second, 7*time.Second, 1<<20, int64(256)<<20, 50)
	r := health.Evaluate([]store.AuditHealth{tiny}, time.Time{}, evalNow, nil)
	if r.Status != health.StatusOK || len(r.Reasons) != 0 {
		t.Fatalf("tiny live file = %q %+v, want ok without coverage reason", r.Status, r.Reasons)
	}

	// Full capacity (total_file_bytes == max_rollover_files * max_file_size_bytes)
	// keeps the previous elapsed-window behavior.
	full := func(oldestAgo, newestAgo time.Duration) store.AuditHealth {
		return coverageWithLimits(oldestAgo, newestAgo, 4000, 1000, 4)
	}
	r = health.Evaluate([]store.AuditHealth{full(10*time.Hour, 5*time.Hour)}, time.Time{}, evalNow, nil)
	if r.Status != health.StatusWarn || len(r.Reasons) != 1 || r.Reasons[0].Code != health.CodeCoverageAtRisk ||
		!strings.Contains(r.Reasons[0].Message, "estimada") ||
		!strings.Contains(r.Reasons[0].Message, "~10.0 h") ||
		!strings.Contains(r.Reasons[0].Message, "5.0 h") {
		t.Fatalf("full capacity at 50%% = %q %+v, want warn coverage_at_risk estimated ~10.0 h 5.0 h", r.Status, r.Reasons)
	}
	r = health.Evaluate([]store.AuditHealth{full(10*time.Hour, 10*time.Hour)}, time.Time{}, evalNow, nil)
	if r.Status != health.StatusCritical || len(r.Reasons) != 1 || r.Reasons[0].Code != health.CodeCoverageExceeded ||
		!strings.Contains(r.Reasons[0].Message, "estimada") ||
		!strings.Contains(r.Reasons[0].Message, "10.0 h") {
		t.Fatalf("full capacity at 100%% = %q %+v, want critical coverage_exceeded estimated", r.Status, r.Reasons)
	}

	// Missing capacity or total bytes falls back to plain elapsed, without the
	// estimated wording.
	for name, a := range map[string]store.AuditHealth{
		"zero total file bytes": coverageWithLimits(10*time.Hour, 6*time.Hour, 0, 1000, 4),
		"zero max file size":    coverageWithLimits(10*time.Hour, 6*time.Hour, 100, 0, 4),
		"zero max rollover":     coverageWithLimits(10*time.Hour, 6*time.Hour, 100, 1000, 0),
		"missing limits":        coverageWithLimits(10*time.Hour, 6*time.Hour, 100, 0, 0),
	} {
		t.Run("fallback "+name, func(t *testing.T) {
			r := health.Evaluate([]store.AuditHealth{a}, time.Time{}, evalNow, nil)
			if r.Status != health.StatusWarn || len(r.Reasons) != 1 || r.Reasons[0].Code != health.CodeCoverageAtRisk ||
				strings.Contains(r.Reasons[0].Message, "estimada") ||
				!strings.Contains(r.Reasons[0].Message, "Cobertura de auditoría: ~10.0 h") ||
				!strings.Contains(r.Reasons[0].Message, "6.0 h") {
				t.Fatalf("fallback = %q %+v, want plain elapsed 10.0 h / 6.0 h", r.Status, r.Reasons)
			}
		})
	}

	// Future oldest file time is unusable even with retention facts.
	futureOldest := with(func(a *store.AuditHealth) {
		a.OldestFileUnixMs = ptr(evalNow.Add(time.Hour).UnixMilli())
		a.NewestEventAt = ptr(evalNow.Add(-time.Hour))
		a.TotalFileBytes = ptr(int64(1000))
		a.MaxFileSizeBytes = ptr(int64(1000))
		a.MaxRolloverFiles = ptr(int64(4))
	})
	r = health.Evaluate([]store.AuditHealth{futureOldest}, time.Time{}, evalNow, nil)
	if r.Status != health.StatusOK || len(r.Reasons) != 0 {
		t.Fatalf("future oldest = %q %+v, want no coverage reason", r.Status, r.Reasons)
	}

	// Future newest_event falls back to lag_seconds in the estimated path too.
	futureNewest := full(10*time.Hour, time.Minute)
	futureNewest.NewestEventAt = ptr(evalNow.Add(time.Hour))
	futureNewest.LagSeconds = ptr(int64(6 * 3600))
	r = health.Evaluate([]store.AuditHealth{futureNewest}, time.Time{}, evalNow, nil)
	if r.Status != health.StatusWarn || len(r.Reasons) != 1 || r.Reasons[0].Code != health.CodeCoverageAtRisk ||
		!strings.Contains(r.Reasons[0].Message, "estimada") ||
		!strings.Contains(r.Reasons[0].Message, "6.0 h") {
		t.Fatalf("future newest fallback = %q %+v, want warn estimated 6.0 h", r.Status, r.Reasons)
	}
}
