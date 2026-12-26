package health_test

import (
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/store"
)

func hasCode(r health.Result, code string) bool {
	for _, x := range r.Reasons {
		if x.Code == code {
			return true
		}
	}
	return false
}

func reasonByCode(r health.Result, code string) (health.Reason, bool) {
	for _, x := range r.Reasons {
		if x.Code == code {
			return x, true
		}
	}
	return health.Reason{}, false
}

func TestEvaluateExclusionsDegraded(t *testing.T) {
	msg := "2 de 5 reglas de exclusión aplican; SQL Server error 191; reintento completo en 10 min"
	a := with(func(a *store.AuditHealth) { a.DegradedMessage = ptr(msg) })
	r := health.Evaluate([]store.AuditHealth{a}, evalNow, evalNow, nil)
	if r.Status != health.StatusWarn || strings.Join(codes(r), ",") != "exclusions_degraded" {
		t.Fatalf("got %q %v, want warn [exclusions_degraded]", r.Status, codes(r))
	}
	got, _ := reasonByCode(r, health.CodeExclusionsDegraded)
	if got.Message != msg {
		t.Fatalf("message = %q, want exact degraded_message %q", got.Message, msg)
	}
	if _, ok := reasonByCode(r, health.CodeReadError); ok {
		t.Fatal("degraded exclusions must not produce read_error")
	}

	// Degraded does not suppress other reasons.
	both := with(func(a *store.AuditHealth) {
		a.DegradedMessage = ptr(msg)
		a.LastErrorMessage = ptr("old agent degraded text")
	})
	r = health.Evaluate([]store.AuditHealth{both}, evalNow, evalNow, nil)
	if r.Status != health.StatusCritical || !hasCode(r, health.CodeReadError) || !hasCode(r, health.CodeExclusionsDegraded) {
		t.Fatalf("degraded+read error = %q %v, want critical with both", r.Status, codes(r))
	}
	withLag := with(func(a *store.AuditHealth) { a.DegradedMessage = ptr(msg); a.LagSeconds = ptr(int64(1000)) })
	r = health.Evaluate([]store.AuditHealth{withLag}, evalNow, evalNow, nil)
	if !hasCode(r, health.CodeLag) || !hasCode(r, health.CodeExclusionsDegraded) {
		t.Fatalf("degraded+lag = %v, want both", codes(r))
	}
}

func coverageAudit(oldestAgo, newestAgo time.Duration) store.AuditHealth {
	return with(func(a *store.AuditHealth) {
		a.OldestFileUnixMs = ptr(evalNow.Add(-oldestAgo).UnixMilli())
		if newestAgo >= 0 {
			a.NewestEventAt = ptr(evalNow.Add(-newestAgo))
		}
	})
}

func TestEvaluateReadingDegraded(t *testing.T) {
	tests := []struct {
		name     string
		mode     string
		status   string
		es       string
		en       string
		degraded bool
	}{
		{"whole pattern warns", store.ReadingModeWholePattern, health.StatusWarn,
			"El agente lee la ruta de auditoría con un solo cursor en lugar de archivo por archivo",
			"The agent reads the audit path with a single cursor instead of file by file", true},
		{"full scan fallback warns", store.ReadingModeFullScanFallback, health.StatusWarn,
			"El agente está releyendo todos los archivos de auditoría porque falló la lectura incremental",
			"The agent is re-reading all audit files because the incremental read failed", true},
		{"per file is ok", store.ReadingModePerFile, health.StatusOK, "", "", false},
		{"unknown is ok", store.ReadingModeUnknown, health.StatusOK, "", "", false},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			a := with(func(a *store.AuditHealth) { a.ReadingMode = tc.mode })
			for _, lang := range []struct {
				lang i18n.Lang
				want string
			}{{i18n.ES, tc.es}, {i18n.EN, tc.en}} {
				r := health.EvaluateLang(lang.lang, []store.AuditHealth{a}, evalNow, evalNow, nil)
				if r.Status != tc.status {
					t.Fatalf("%s status = %q, want %q (reasons %v)", lang.lang, r.Status, tc.status, codes(r))
				}
				got, ok := reasonByCode(r, "reading_degraded")
				if !tc.degraded {
					if ok {
						t.Fatalf("%s got reading_degraded for %q", lang.lang, tc.mode)
					}
					continue
				}
				if !ok || got.Message != lang.want || got.Path != a.Path {
					t.Fatalf("%s reason = %+v (found %v), want message %q", lang.lang, got, ok, lang.want)
				}
			}
		})
	}
}

func TestEvaluateCoverageThresholds(t *testing.T) {
	tests := []struct {
		name   string
		audit  store.AuditHealth
		status string
		codes  []string
	}{
		{"half window exactly warns", coverageAudit(10*time.Hour, 5*time.Hour), health.StatusWarn, []string{health.CodeCoverageAtRisk}},
		{"below half window is ok", coverageAudit(10*time.Hour, 4*time.Hour+59*time.Minute), health.StatusOK, nil},
		{"six hours behind a ten hour window warns", coverageAudit(10*time.Hour, 6*time.Hour), health.StatusWarn, []string{health.CodeCoverageAtRisk}},
		{"full window is critical", coverageAudit(10*time.Hour, 10*time.Hour), health.StatusCritical, []string{health.CodeCoverageExceeded}},
		{"past full window stays critical", coverageAudit(10*time.Hour, 11*time.Hour), health.StatusCritical, []string{health.CodeCoverageExceeded}},
		{"missing oldest is ignored", with(func(a *store.AuditHealth) {
			a.NewestEventAt = ptr(evalNow.Add(-20 * time.Hour))
		}), health.StatusOK, nil},
		{"zero oldest is ignored", with(func(a *store.AuditHealth) {
			a.OldestFileUnixMs = ptr(int64(0))
			a.NewestEventAt = ptr(evalNow.Add(-20 * time.Hour))
		}), health.StatusOK, nil},
		{"future oldest is unusable", with(func(a *store.AuditHealth) {
			a.OldestFileUnixMs = ptr(evalNow.Add(time.Hour).UnixMilli())
			a.NewestEventAt = ptr(evalNow.Add(-20 * time.Hour))
		}), health.StatusOK, nil},
		{"future newest falls back to lag_seconds", with(func(a *store.AuditHealth) {
			a.OldestFileUnixMs = ptr(evalNow.Add(-10 * time.Hour).UnixMilli())
			a.NewestEventAt = ptr(evalNow.Add(time.Hour))
			a.LagSeconds = ptr(int64(6 * 3600))
		}), health.StatusWarn, []string{health.CodeCoverageAtRisk}},
		{"future newest without lag is unusable", with(func(a *store.AuditHealth) {
			a.OldestFileUnixMs = ptr(evalNow.Add(-10 * time.Hour).UnixMilli())
			a.NewestEventAt = ptr(evalNow.Add(time.Hour))
		}), health.StatusOK, nil},
		{"missing newest event uses lag_seconds", with(func(a *store.AuditHealth) {
			a.OldestFileUnixMs = ptr(evalNow.Add(-10 * time.Hour).UnixMilli())
			a.LagSeconds = ptr(int64(6 * 3600))
		}), health.StatusWarn, []string{health.CodeCoverageAtRisk}},
		{"prefers newest event over lag_seconds", with(func(a *store.AuditHealth) {
			a.OldestFileUnixMs = ptr(evalNow.Add(-10 * time.Hour).UnixMilli())
			a.NewestEventAt = ptr(evalNow.Add(-time.Minute))
			a.LagSeconds = ptr(int64(6 * 3600))
		}), health.StatusOK, nil},
		{"no newest and no lag is ignored", with(func(a *store.AuditHealth) {
			a.OldestFileUnixMs = ptr(evalNow.Add(-10 * time.Hour).UnixMilli())
		}), health.StatusOK, nil},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			// lastSeen zero keeps the existing online lag reason out of the way; coverage
			// still evaluates from the last known audit values.
			r := health.Evaluate([]store.AuditHealth{tc.audit}, time.Time{}, evalNow, nil)
			if r.Status != tc.status || strings.Join(codes(r), ",") != strings.Join(tc.codes, ",") {
				t.Fatalf("got %q %v, want %q %v", r.Status, codes(r), tc.status, tc.codes)
			}
		})
	}
}

func TestEvaluateCoverageMessagesAndOffline(t *testing.T) {
	// Example message: ten hour window, six hours behind.
	r := health.Evaluate([]store.AuditHealth{coverageAudit(10*time.Hour, 6*time.Hour)}, evalNow, evalNow, nil)
	got, ok := reasonByCode(r, health.CodeCoverageAtRisk)
	if !ok {
		t.Fatalf("no coverage_at_risk in %+v", r.Reasons)
	}
	if !strings.Contains(got.Message, "Cobertura de auditoría: ~10.0 h") || !strings.Contains(got.Message, "6.0 h") {
		t.Fatalf("message = %q, want hours with one decimal", got.Message)
	}
	if got.Path != "D:\\a\\*.sqlaudit" {
		t.Fatalf("path = %q, want source audit path", got.Path)
	}

	// Coverage works while the agent is offline, using its last known values.
	offline := coverageAudit(10*time.Hour, 6*time.Hour)
	r = health.Evaluate([]store.AuditHealth{offline}, evalNow.Add(-6*time.Minute), evalNow, nil)
	if r.Status != health.StatusCritical || !hasCode(r, health.CodeAgentOffline) || !hasCode(r, health.CodeCoverageAtRisk) {
		t.Fatalf("offline coverage = %q %v", r.Status, codes(r))
	}
	// Even if the newest event is stale enough for coverage_exceeded while offline.
	offline = coverageAudit(10*time.Hour, 10*time.Hour)
	r = health.Evaluate([]store.AuditHealth{offline}, evalNow.Add(-6*time.Minute), evalNow, nil)
	if !hasCode(r, health.CodeCoverageExceeded) {
		t.Fatalf("offline coverage_exceeded missing: %v", codes(r))
	}
}

func TestEvaluateCoverageUsesNewestPathAndDegradedDoesNotSuppress(t *testing.T) {
	oldestPath := coverageAudit(10*time.Hour, 6*time.Hour)
	oldestPath.Path = "old"
	newestPath := coverageAudit(20*time.Hour, time.Minute)
	newestPath.Path = "new"
	r := health.Evaluate([]store.AuditHealth{oldestPath, newestPath}, evalNow, evalNow, nil)
	if hasCode(r, health.CodeCoverageAtRisk) || hasCode(r, health.CodeCoverageExceeded) {
		t.Fatalf("coverage must use the newest active path, got %v", codes(r))
	}
	// The newest path without coverage facts produces no coverage reason even if
	// an older path has facts.
	newestNoFacts := with(func(a *store.AuditHealth) {
		a.Path = "new"
		a.NewestEventAt = ptr(evalNow.Add(-time.Second))
	})
	r = health.Evaluate([]store.AuditHealth{oldestPath, newestNoFacts}, evalNow, evalNow, nil)
	if hasCode(r, health.CodeCoverageAtRisk) || hasCode(r, health.CodeCoverageExceeded) {
		t.Fatalf("newest path without oldest file must produce no coverage reason, got %v", codes(r))
	}

	// A future newest_event makes that path unusable; selection falls back to a stale path.
	futureNewest := with(func(a *store.AuditHealth) {
		a.Path = "future"
		a.OldestFileUnixMs = ptr(evalNow.Add(-30 * time.Hour).UnixMilli())
		a.NewestEventAt = ptr(evalNow.Add(time.Hour))
	})
	r = health.Evaluate([]store.AuditHealth{oldestPath, futureNewest}, time.Time{}, evalNow, nil)
	if !hasCode(r, health.CodeCoverageAtRisk) {
		t.Fatalf("future newest path must be skipped in favor of stale path, got %v", codes(r))
	}

	degradedAndCoverage := coverageAudit(10*time.Hour, 6*time.Hour)
	degradedAndCoverage.DegradedMessage = ptr("1 de 3 reglas aplican; reintento en 20 min")
	r = health.Evaluate([]store.AuditHealth{degradedAndCoverage}, evalNow, evalNow, nil)
	if r.Status != health.StatusWarn || !hasCode(r, health.CodeCoverageAtRisk) || !hasCode(r, health.CodeExclusionsDegraded) {
		t.Fatalf("degraded+coverage = %q %v, want both warnings", r.Status, codes(r))
	}
}
