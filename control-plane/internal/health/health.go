// Package health turns the audit health an agent reports into an operator
// status (Evaluate is pure: no I/O, no clock) and announces status changes (Monitor).
package health

import (
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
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
	CodeAuditNotice   = "audit_notice"
	CodeLag           = "lag"
	CodeAgentOffline  = "agent_offline"
	CodeDiskLow       = "disk_low"

	CodeExclusionsDegraded = "exclusions_degraded"
	CodeCoverageAtRisk     = "coverage_at_risk"
	CodeCoverageExceeded   = "coverage_exceeded"
	CodeReadingDegraded    = "reading_degraded"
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
// its last heartbeat (zero when it never sent one). Its messages are Spanish;
// use EvaluateLang to select a language. Lag is only judged while the agent is
// online (within OnlineWindow: an offline agent cannot have fresh data). A
// heartbeat older than OfflineThreshold is critical (agent_offline, listed
// first). spec, when not nil, adds the configuration drift reasons (nil: the
// agent never sent its audit specifications, no drift reason). No audits and no
// heartbeat means the agent never reported: unknown.
func Evaluate(audits []store.AuditHealth, lastSeen, now time.Time, spec *SpecInput) Result {
	return EvaluateLang(i18n.ES, audits, lastSeen, now, spec)
}

// EvaluateLang is Evaluate with operator messages in lang.
func EvaluateLang(lang i18n.Lang, audits []store.AuditHealth, lastSeen, now time.Time, spec *SpecInput) Result {
	online := !lastSeen.IsZero() && now.Sub(lastSeen) <= OnlineWindow
	silent := !lastSeen.IsZero() && now.Sub(lastSeen) > OfflineThreshold
	if len(audits) == 0 && !silent {
		return Result{Status: StatusUnknown, Reasons: []Reason{{Code: CodeNoData, Message: i18n.Pick(lang, "sin datos de salud", "no health data")}}}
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
		mins := int(now.Sub(lastSeen) / time.Minute)
		add(StatusCritical, Reason{CodeAgentOffline, i18n.Pick(lang,
			fmt.Sprintf("Agente sin reportar desde hace %d min", mins),
			fmt.Sprintf("Agent not reporting for %d min", mins)), ""})
	}
	for _, a := range audits {
		name := a.AuditName
		if name == "" {
			name = a.Path
		}
		switch {
		case a.Enabled != nil && !*a.Enabled:
			add(StatusCritical, Reason{CodeAuditDisabled, i18n.Pick(lang,
				fmt.Sprintf("La auditoría «%s» está deshabilitada", name),
				fmt.Sprintf("Audit \"%s\" is disabled", name)), a.Path})
		case a.StatusDesc != nil && !strings.EqualFold(*a.StatusDesc, "STARTED"):
			add(StatusCritical, Reason{CodeAuditStopped, i18n.Pick(lang,
				fmt.Sprintf("La auditoría «%s» no está iniciada (estado %s)", name, *a.StatusDesc),
				fmt.Sprintf("Audit \"%s\" is not started (status %s)", name, *a.StatusDesc)), a.Path})
		}
		if (a.LastErrorCode != nil && *a.LastErrorCode != 0) || (a.LastErrorMessage != nil && *a.LastErrorMessage != "") {
			add(StatusCritical, Reason{CodeReadError, i18n.Pick(lang, "Error al leer los archivos de auditoría", "Error reading audit files") + errorDetail(lang, a), a.Path})
		}
		if a.Notice != "" {
			add(StatusWarn, Reason{CodeAuditNotice, auditNoticeMessage(lang, a.Notice), a.Path})
		}
		if a.DegradedMessage != nil && *a.DegradedMessage != "" {
			add(StatusWarn, Reason{CodeExclusionsDegraded, *a.DegradedMessage, a.Path})
		}
		if a.ReadingMode == store.ReadingModeWholePattern || a.ReadingMode == store.ReadingModeFullScanFallback {
			add(StatusWarn, Reason{CodeReadingDegraded, readingDegradedMessage(lang, a.ReadingMode), a.Path})
		}
		if online && a.LagSeconds != nil && *a.LagSeconds > lagWarnSeconds {
			st := StatusWarn
			if *a.LagSeconds > lagCriticalSeconds {
				st = StatusCritical
			}
			d := *a.LagSeconds / 60
			add(st, Reason{CodeLag, i18n.Pick(lang,
				fmt.Sprintf("Sin eventos nuevos hace %d min", d),
				fmt.Sprintf("No new events for %d min", d)), a.Path})
		}
		if a.DiskFreeBytes != nil && *a.DiskFreeBytes < diskWarnBytes {
			st := StatusWarn
			if *a.DiskFreeBytes < diskCriticalBytes {
				st = StatusCritical
			}
			add(st, Reason{CodeDiskLow, i18n.Pick(lang, "Poco espacio en disco: ", "Low disk space: ") + diskDetail(lang, a), a.Path})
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
						add(StatusCritical, Reason{CodeCoverageExceeded, coverageMessage(lang, window, lag, true, estimated), cov.Path})
					case lag*2 >= window:
						add(StatusWarn, Reason{CodeCoverageAtRisk, coverageMessage(lang, window, lag, false, estimated), cov.Path})
					}
				}
			}
		}
	}
	if spec != nil {
		for _, f := range driftFindings(lang, *spec, len(audits) > 0) {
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

func auditNoticeMessage(lang i18n.Lang, notice string) string {
	return i18n.Pick(lang, "Aviso de lectura de auditoría: ", "Audit reading notice: ") + notice
}

func readingDegradedMessage(lang i18n.Lang, mode string) string {
	if mode == store.ReadingModeFullScanFallback {
		return i18n.Pick(lang,
			"El agente está releyendo todos los archivos de auditoría porque falló la lectura incremental",
			"The agent is re-reading all audit files because the incremental read failed")
	}
	return i18n.Pick(lang,
		"El agente lee la ruta de auditoría con un solo cursor en lugar de archivo por archivo",
		"The agent reads the audit path with a single cursor instead of file by file")
}

func coverageMessage(lang i18n.Lang, window, lag time.Duration, exceeded, estimated bool) string {
	prefix := i18n.Pick(lang, "Cobertura de auditoría", "Audit coverage")
	if estimated {
		prefix = i18n.Pick(lang, "Cobertura estimada de auditoría", "Estimated audit coverage")
	}
	base := i18n.Pick(lang,
		fmt.Sprintf("%s: ~%.1f h; el agente está atrasado %.1f h", prefix, window.Hours(), lag.Hours()),
		fmt.Sprintf("%s: ~%.1f h; the agent is lagging %.1f h", prefix, window.Hours(), lag.Hours()))
	if exceeded {
		return base + i18n.Pick(lang, " (los archivos de auditoría pueden estar rotando y perdiéndose)", " (audit files may be rolling over and being lost)")
	}
	return base + i18n.Pick(lang, " (riesgo de perder eventos antes de leerlos)", " (risk of losing events before reading them)")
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

func errorDetail(lang i18n.Lang, a store.AuditHealth) string {
	var parts []string
	if a.LastErrorCode != nil {
		parts = append(parts, i18n.Pick(lang,
			fmt.Sprintf("código %d", *a.LastErrorCode),
			fmt.Sprintf("code %d", *a.LastErrorCode)))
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
func diskDetail(lang i18n.Lang, a store.AuditHealth) string {
	free := float64(*a.DiskFreeBytes) / (1 << 30)
	s := i18n.Pick(lang,
		fmt.Sprintf("%.1f GB libres", free),
		fmt.Sprintf("%.1f GB free", free))
	if a.DiskTotalBytes != nil && *a.DiskTotalBytes > 0 {
		s += fmt.Sprintf(" (%d %%)", *a.DiskFreeBytes*100 / *a.DiskTotalBytes)
	}
	return s
}
