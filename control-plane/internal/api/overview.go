package api

import (
	"time"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/store"
)

type healthReasonResponse struct {
	Code    string `json:"code"`
	Message string `json:"message"`
	Path    string `json:"path"`
}

type auditErrorResponse struct {
	Code    *int32  `json:"code"`
	Message *string `json:"message"`
}

type auditHealthResponse struct {
	Path           string              `json:"path"`
	AuditName      string              `json:"audit_name"`
	Enabled        *bool               `json:"enabled"`
	StatusDesc     *string             `json:"status_desc"`
	NewestEventAt  *string             `json:"newest_event_at"`
	LagSeconds     *int64              `json:"lag_seconds"`
	DiskFreeBytes  *int64              `json:"disk_free_bytes"`
	DiskTotalBytes *int64              `json:"disk_total_bytes"`
	LastError      *auditErrorResponse `json:"last_error"`
}

// agentHealthResponse is the additive `health` object of GET /api/agents.
type agentHealthResponse struct {
	Status     string                 `json:"status"`
	Reasons    []healthReasonResponse `json:"reasons"`
	Audits     []auditHealthResponse  `json:"audits"`
	ReportedAt *string                `json:"reported_at"`
}

// agentsHealthSummary counts agents needing attention (overview `agents_health`).
type agentsHealthSummary struct {
	Warn     int `json:"warn"`
	Critical int `json:"critical"`
}

// agentHealth evaluates one agent's reported audits at the given time.
func agentHealth(a store.Agent, audits []store.AuditHealth, now time.Time) agentHealthResponse {
	res := health.Evaluate(audits, isAgentOnline(a.LastSeenAt, now))
	out := agentHealthResponse{
		Status:  res.Status,
		Reasons: make([]healthReasonResponse, 0, len(res.Reasons)),
		Audits:  make([]auditHealthResponse, 0, len(audits)),
	}
	for _, r := range res.Reasons {
		out.Reasons = append(out.Reasons, healthReasonResponse{Code: r.Code, Message: r.Message, Path: r.Path})
	}
	var reported time.Time
	for _, h := range audits {
		item := auditHealthResponse{
			Path: h.Path, AuditName: h.AuditName, Enabled: h.Enabled, StatusDesc: h.StatusDesc,
			LagSeconds: h.LagSeconds, DiskFreeBytes: h.DiskFreeBytes, DiskTotalBytes: h.DiskTotalBytes,
		}
		if h.NewestEventAt != nil {
			item.NewestEventAt = formatTimePtr(*h.NewestEventAt)
		}
		if h.LastErrorCode != nil || h.LastErrorMessage != nil {
			item.LastError = &auditErrorResponse{Code: h.LastErrorCode, Message: h.LastErrorMessage}
		}
		out.Audits = append(out.Audits, item)
		if h.ReportedAt.After(reported) {
			reported = h.ReportedAt
		}
	}
	out.ReportedAt = formatTimePtr(reported)
	return out
}
