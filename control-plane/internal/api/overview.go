package api

import (
	"context"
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
	// FollowedCoverage tells, per followed table of the agent's instance, whether
	// a platform database audit specification covers it. Empty while the agent
	// has not reported its specifications (coverage unknown).
	FollowedCoverage []followedCoverageResponse `json:"followed_coverage"`
}

type followedCoverageResponse struct {
	Instance      string `json:"instance"`
	Database      string `json:"database"`
	Schema        string `json:"schema"`
	Table         string `json:"table"`
	CoveredBySpec bool   `json:"covered_by_spec"`
}

// driftInputs is what the configuration drift of every agent is computed from.
type driftInputs struct {
	specs      map[string]store.SpecState
	categories map[string]string
	followed   map[string][]store.FollowedTable // by instance id
}

// loadDriftInputs reads the reported specifications and the instance
// categories; withFollowed also reads the followed tables (only the agents
// list shows coverage).
func (s *server) loadDriftInputs(ctx context.Context, withFollowed bool) (*driftInputs, error) {
	specs, err := s.store.ListAgentSpecState(ctx)
	if err != nil {
		return nil, err
	}
	cats, err := s.store.ListInstanceCategories(ctx)
	if err != nil {
		return nil, err
	}
	in := &driftInputs{specs: specs, categories: cats, followed: map[string][]store.FollowedTable{}}
	if withFollowed && len(specs) > 0 {
		all, err := s.store.ListFollowedTableKeys(ctx)
		if err != nil {
			return nil, err
		}
		for _, f := range all {
			in.followed[f.InstanceID] = append(in.followed[f.InstanceID], f)
		}
	}
	return in, nil
}

// agentsHealthSummary counts agents needing attention (overview `agents_health`).
type agentsHealthSummary struct {
	Warn     int `json:"warn"`
	Critical int `json:"critical"`
}

// agentHealth evaluates one agent's reported audits at the given time.
func agentHealth(a store.Agent, audits []store.AuditHealth, now time.Time, in *driftInputs) agentHealthResponse {
	spec := health.NewSpecInput(in.specs, in.categories, a)
	res := health.Evaluate(audits, a.LastSeenAt, now, spec)
	out := agentHealthResponse{
		Status:  res.Status,
		Reasons: make([]healthReasonResponse, 0, len(res.Reasons)),
		Audits:  make([]auditHealthResponse, 0, len(audits)),

		FollowedCoverage: []followedCoverageResponse{},
	}
	if spec != nil && spec.State.ConfigErrorCode == nil && spec.State.ConfigErrorMessage == nil && !spec.State.Truncated {
		for _, c := range health.FollowedCoverage(spec.State, in.followed[a.InstanceID]) {
			out.FollowedCoverage = append(out.FollowedCoverage, followedCoverageResponse{
				Instance: c.Instance, Database: c.Database, Schema: c.Schema, Table: c.Table, CoveredBySpec: c.CoveredBySpec})
		}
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
