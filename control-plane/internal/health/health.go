// Package health turns the audit health an agent reports into an operator
// status (Evaluate is pure: no I/O, no clock) and announces status changes (Monitor).
package health

import (
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// Statuses, from best to worst (unknown means no report yet).
const (
	StatusOK       = "ok"
	StatusWarn     = "warn"
	StatusCritical = "critical"
	StatusUnknown  = "unknown"
)

// Stable machine codes of a Reason.
const (
	CodeNoData        = "no_data"
	CodeAuditDisabled = "audit_disabled"
	CodeAuditStopped  = "audit_stopped"
	CodeReadError     = "read_error"
	CodeLag           = "lag"
	CodeAgentOffline  = "agent_offline"
	CodeDiskLow       = "disk_low"

	CodeExclusionsDegraded = "exclusions_degraded"
	CodeCoverageAtRisk     = "coverage_at_risk"
	CodeCoverageExceeded   = "coverage_exceeded"
)

// OnlineWindow is how recent an agent's last heartbeat must be to count as
// online (the UI "en línea" flag; lag is only judged while online).
const OnlineWindow = 2 * time.Minute

// OfflineThreshold is how long an agent may stay silent before it is critical
// (reason agent_offline). Fixed for now; configurable later. Between
// OnlineWindow and OfflineThreshold the agent is offline but not yet alarming.
const OfflineThreshold = 5 * time.Minute

// Thresholds (fixed for now; configurable later).
const (
	lagWarnSeconds     = 15 * 60
	lagCriticalSeconds = 60 * 60
	diskWarnBytes      = int64(2) << 30
	diskCriticalBytes  = int64(512) << 20
)

// Reason is one finding: a stable code, a Spanish message for operators and the
// audit path it refers to (empty for agent-wide reasons).
type Reason struct {
	Code    string
	Message string
	Path    string
}

// Result is the status of an agent and the reasons behind it.
type Result struct {
	Status  string
	Reasons []Reason
}

// Evaluate computes the agent status from its reported audits and the time of
// its last heartbeat (zero when it never sent one). Lag is only judged while
// the agent is online (within OnlineWindow: an offline agent cannot have fresh
// data). A heartbeat older than OfflineThreshold is critical (agent_offline,
// listed first). spec, when not nil, adds the configuration drift reasons (nil:
// the agent never sent its audit specifications, no drift reason). No audits and no heartbeat means the agent never reported:
// unknown.
func Evaluate(audits []store.AuditHealth, lastSeen, now time.Time, spec *SpecInput) Result {
	online := !lastSeen.IsZero() && now.Sub(lastSeen) <= OnlineWindow
	silent := !lastSeen.IsZero() && now.Sub(lastSeen) > OfflineThreshold
	if len(audits) == 0 && !silent {
		return Result{Status: StatusUnknown, Reasons: []Reason{{Code: CodeNoData, Message: "sin datos de salud"}}}
	}
	res := Result{Status: StatusOK}
	var ranks []int
	add := func(status string, r Reason) {
		res.Reasons = append(res.Reasons, r)
		ranks = append(ranks, rank(status))
		if rank(status) > rank(res.Status) {
			res.Status = status
		}
	}
	if silent {
		add(StatusCritical, Reason{CodeAgentOffline, fmt.Sprintf("Agente sin reportar desde hace %d min", int(now.Sub(lastSeen)/time.Minute)), ""})
	}
	for _, a := range audits {
		name := a.AuditName
		if name == "" {
			name = a.Path
		}
		switch {
		case a.Enabled != nil && !*a.Enabled:
			add(StatusCritical, Reason{CodeAuditDisabled, fmt.Sprintf("La auditoría «%s» está deshabilitada", name), a.Path})
		case a.StatusDesc != nil && !strings.EqualFold(*a.StatusDesc, "STARTED"):
			add(StatusCritical, Reason{CodeAuditStopped, fmt.Sprintf("La auditoría «%s» no está iniciada (estado %s)", name, *a.StatusDesc), a.Path})
		}
		if (a.LastErrorCode != nil && *a.LastErrorCode != 0) || (a.LastErrorMessage != nil && *a.LastErrorMessage != "") {
			add(StatusCritical, Reason{CodeReadError, "Error al leer los archivos de auditoría" + errorDetail(a), a.Path})
		}
		if a.DegradedMessage != nil && *a.DegradedMessage != "" {
			add(StatusWarn, Reason{CodeExclusionsDegraded, *a.DegradedMessage, a.Path})
		}
		if online && a.LagSeconds != nil && *a.LagSeconds > lagWarnSeconds {
			st := StatusWarn
			if *a.LagSeconds > lagCriticalSeconds {
				st = StatusCritical
			}
			add(st, Reason{CodeLag, fmt.Sprintf("Sin eventos nuevos hace %d min", *a.LagSeconds/60), a.Path})
		}
		if a.DiskFreeBytes != nil && *a.DiskFreeBytes < diskWarnBytes {
			st := StatusWarn
			if *a.DiskFreeBytes < diskCriticalBytes {
				st = StatusCritical
			}
			add(st, Reason{CodeDiskLow, "Poco espacio en disco: " + diskDetail(a), a.Path})
		}
	}
	// Coverage uses the last known values of the most recently active audit path,
	// also while the agent is offline. The window estimates retention from the
	// configured capacity and the average ingest rate when those facts exist.
	if cov := newestCoveragePath(audits, now); cov != nil && cov.OldestFileUnixMs != nil && *cov.OldestFileUnixMs > 0 {
		oldest := time.UnixMilli(*cov.OldestFileUnixMs).UTC()
		elapsed := now.Sub(oldest)
		if elapsed > 0 {
			var totalBytes, maxFileSize, maxRollover int64
			if cov.TotalFileBytes != nil {
				totalBytes = *cov.TotalFileBytes
			}
			if cov.MaxFileSizeBytes != nil {
				maxFileSize = *cov.MaxFileSizeBytes
			}
			if cov.MaxRolloverFiles != nil {
				maxRollover = *cov.MaxRolloverFiles
			}
			window, estimated := coverageWindow(elapsed, totalBytes, maxFileSize, maxRollover)
			if window > 0 {
				var lag time.Duration
				hasLag := false
				if cov.NewestEventAt != nil {
					if d := now.Sub(cov.NewestEventAt.UTC()); d >= 0 {
						lag, hasLag = d, true
					}
				}
				if !hasLag && cov.LagSeconds != nil && *cov.LagSeconds >= 0 {
					lag, hasLag = time.Duration(*cov.LagSeconds)*time.Second, true
				}
				if hasLag {
					switch {
					case lag >= window:
						add(StatusCritical, Reason{CodeCoverageExceeded, coverageMessage(window, lag, true, estimated), cov.Path})
					case lag*2 >= window:
						add(StatusWarn, Reason{CodeCoverageAtRisk, coverageMessage(window, lag, false, estimated), cov.Path})
					}
				}
			}
		}
	}
	if spec != nil {
		for _, f := range driftFindings(*spec, len(audits) > 0) {
			add(f.status, f.reason)
		}
	}
	// Worst first; audit order is kept among equals.
	idx := make([]int, len(ranks))
	for i := range idx {
		idx[i] = i
	}
	sort.SliceStable(idx, func(i, j int) bool { return ranks[idx[i]] > ranks[idx[j]] })
	sorted := make([]Reason, len(idx))
	for i, k := range idx {
		sorted[i] = res.Reasons[k]
	}
	res.Reasons = sorted
	return res
}

// newestCoveragePath returns the audit path with the newest known event time
// (or the smallest reported lag when no event time is known), the last known
// active path for coverage. It returns nil when no path has either fact.
func newestCoveragePath(audits []store.AuditHealth, now time.Time) *store.AuditHealth {
	var best *store.AuditHealth
	var bestAt time.Time
	for i := range audits {
		a := &audits[i]
		var at time.Time
		switch {
		case a.NewestEventAt != nil && !a.NewestEventAt.IsZero() && !a.NewestEventAt.After(now):
			at = a.NewestEventAt.UTC()
		case a.LagSeconds != nil && *a.LagSeconds >= 0:
			at = now.Add(-time.Duration(*a.LagSeconds) * time.Second)
		default:
			continue
		}
		if best == nil || at.After(bestAt) {
			best, bestAt = a, at
		}
	}
	return best
}

func coverageWindow(elapsed time.Duration, totalBytes, maxFileSize, maxRollover int64) (time.Duration, bool) {
	if totalBytes > 0 && maxFileSize > 0 && maxRollover > 0 {
		capacity := float64(maxFileSize) * float64(maxRollover)
		seconds := capacity * elapsed.Seconds() / float64(totalBytes)
		const maxDuration = time.Duration(1<<63 - 1)
		if seconds >= float64(maxDuration)/float64(time.Second) {
			return maxDuration, true
		}
		if seconds > 0 {
			return time.Duration(seconds * float64(time.Second)), true
		}
	}
	return elapsed, false
}

func coverageMessage(window, lag time.Duration, exceeded, estimated bool) string {
	prefix := "Cobertura de auditoría"
	if estimated {
		prefix = "Cobertura estimada de auditoría"
	}
	base := fmt.Sprintf("%s: ~%.1f h; el agente está atrasado %.1f h", prefix, window.Hours(), lag.Hours())
	if exceeded {
		return base + " (los archivos de auditoría pueden estar rotando y perdiéndose)"
	}
	return base + " (riesgo de perder eventos antes de leerlos)"
}

func rank(status string) int {
	switch status {
	case StatusCritical:
		return 2
	case StatusWarn:
		return 1
	}
	return 0
}

func errorDetail(a store.AuditHealth) string {
	var parts []string
	if a.LastErrorCode != nil {
		parts = append(parts, fmt.Sprintf("código %d", *a.LastErrorCode))
	}
	if a.LastErrorMessage != nil && *a.LastErrorMessage != "" {
		parts = append(parts, *a.LastErrorMessage)
	}
	if len(parts) == 0 {
		return ""
	}
	return " (" + strings.Join(parts, ": ") + ")"
}

// diskDetail formats the free space, with its percentage only when the total is known.
func diskDetail(a store.AuditHealth) string {
	free := float64(*a.DiskFreeBytes) / (1 << 30)
	s := fmt.Sprintf("%.1f GB libres", free)
	if a.DiskTotalBytes != nil && *a.DiskTotalBytes > 0 {
		s += fmt.Sprintf(" (%d %%)", *a.DiskFreeBytes*100 / *a.DiskTotalBytes)
	}
	return s
}
