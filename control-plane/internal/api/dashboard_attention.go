package api

import (
	"context"
	"time"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/integrity"
	"github.com/sqlaudit/control-plane/internal/store"
)

type dashboardAttentionItem struct {
	Kind         string  `json:"kind"`
	Code         string  `json:"code"`
	Severity     string  `json:"severity"`
	InstanceID   *string `json:"instance_id"`
	InstanceName *string `json:"instance_name"`
	Count        int64   `json:"count"`
	LastAt       *string `json:"last_at"`
}

type dashboardAttentionIntegrityInstance struct {
	InstanceID   string  `json:"instance_id"`
	Name         string  `json:"name"`
	LastSealAt   *string `json:"last_seal_at"`
	MissingHours int64   `json:"missing_hours"`
	Valid        *bool   `json:"valid"`
}

type dashboardAttentionIntegrity struct {
	LastSealAt   *string                               `json:"last_seal_at"`
	MissingHours int64                                 `json:"missing_hours"`
	Instances    []dashboardAttentionIntegrityInstance `json:"instances"`
}

type dashboardAttentionDeliveries struct {
	Failed       int64   `json:"failed"`
	LastFailedAt *string `json:"last_failed_at"`
}

type dashboardAttentionBaseline struct {
	Changes      int64   `json:"changes"`
	LastChangeAt *string `json:"last_change_at"`
}

type dashboardAttentionMaintenance struct {
	ID           string  `json:"id"`
	InstanceID   *string `json:"instance_id"`
	InstanceName *string `json:"instance_name"`
	StartsAt     string  `json:"starts_at"`
	EndsAt       string  `json:"ends_at"`
	Note         string  `json:"note"`
}

type dashboardAttention struct {
	Items             []dashboardAttentionItem        `json:"items"`
	Integrity         dashboardAttentionIntegrity     `json:"integrity"`
	Deliveries        dashboardAttentionDeliveries    `json:"deliveries"`
	Baseline          dashboardAttentionBaseline      `json:"baseline"`
	MaintenanceActive []dashboardAttentionMaintenance `json:"maintenance_active"`
}

func attentionStringPtr(p *string) *string {
	if p == nil {
		return nil
	}
	v := *p
	return &v
}

func toDashboardAttentionItem(it store.AttentionItem) dashboardAttentionItem {
	return dashboardAttentionItem{
		Kind: it.Kind, Code: it.Code, Severity: it.Severity,
		InstanceID: attentionStringPtr(it.InstanceID), InstanceName: attentionStringPtr(it.InstanceName),
		Count: it.Count, LastAt: formatTimePtrPtr(it.LastAt),
	}
}

// attentionAgentCode maps a health reason code to the attention panel code and
// severity. Audit failures share the audit_error code.
func attentionAgentCode(code string) (string, string, bool) {
	switch code {
	case health.CodeAgentOffline:
		return "agent_offline", "critical", true
	case health.CodeReadError, health.CodeAuditDisabled, health.CodeAuditStopped:
		return "audit_error", "critical", true
	case health.CodeCoverageAtRisk:
		return "coverage_at_risk", "warn", true
	case health.CodeCoverageExceeded:
		return "coverage_exceeded", "critical", true
	case health.CodeExclusionsDegraded:
		return "exclusions_degraded", "warn", true
	}
	return "", "", false
}

func (s *server) dashboardAttention(ctx context.Context, d store.Dashboard, instanceID string, now time.Time, lang i18n.Lang) (dashboardAttention, error) {
	out := dashboardAttention{
		Items:             []dashboardAttentionItem{},
		Integrity:         dashboardAttentionIntegrity{Instances: []dashboardAttentionIntegrityInstance{}},
		Deliveries:        dashboardAttentionDeliveries{Failed: d.Attention.Deliveries.Failed, LastFailedAt: formatTimePtrPtr(d.Attention.Deliveries.LastFailedAt)},
		Baseline:          dashboardAttentionBaseline{Changes: d.Attention.Baseline.Changes, LastChangeAt: formatTimePtrPtr(d.Attention.Baseline.LastChangeAt)},
		MaintenanceActive: []dashboardAttentionMaintenance{},
	}
	items := append([]store.AttentionItem{}, d.Attention.Items...)
	names := map[string]string{}
	for _, in := range d.Attention.Integrity.Instances {
		names[in.InstanceID] = in.Name
	}
	out.Integrity.LastSealAt = formatTimePtrPtr(d.Attention.Integrity.LastSealAt)
	out.Integrity.MissingHours = d.Attention.Integrity.MissingHours
	for _, in := range d.Attention.Integrity.Instances {
		var valid *bool
		mismatches := 0
		res, err := integrity.Verify(ctx, s.store, in.InstanceID, &d.From, &d.To)
		if err != nil {
			s.log.WarnContext(ctx, "verify integrity for dashboard attention failed", "instance_id", in.InstanceID, "error", err)
		} else {
			v := res.Valid
			valid = &v
			mismatches = len(res.Mismatches)
		}
		out.Integrity.Instances = append(out.Integrity.Instances, dashboardAttentionIntegrityInstance{
			InstanceID: in.InstanceID, Name: in.Name, LastSealAt: formatTimePtrPtr(in.LastSealAt),
			MissingHours: in.MissingHours, Valid: valid,
		})
		if valid != nil && !*valid {
			count := int64(mismatches)
			if count < 1 {
				count = 1
			}
			id, name := in.InstanceID, in.Name
			items = append(items, store.AttentionItem{
				Kind: "integrity", Code: "integrity_invalid", Severity: "critical",
				InstanceID: &id, InstanceName: &name, Count: count, LastAt: in.LastSealAt,
			})
		}
	}

	for _, w := range d.Attention.MaintenanceActive {
		out.MaintenanceActive = append(out.MaintenanceActive, dashboardAttentionMaintenance{
			ID: w.ID, InstanceID: attentionStringPtr(w.InstanceID), InstanceName: attentionStringPtr(w.InstanceName),
			StartsAt: formatTime(w.StartsAt), EndsAt: formatTime(w.EndsAt), Note: w.Note,
		})
	}

	agents, err := s.store.ListAgents(ctx)
	if err != nil {
		return dashboardAttention{}, err
	}
	audits, err := s.store.ListAgentAuditHealth(ctx)
	if err != nil {
		return dashboardAttention{}, err
	}
	drift, err := s.loadDriftInputs(ctx, false)
	if err != nil {
		return dashboardAttention{}, err
	}
	for _, a := range agents {
		if instanceID != "" && a.InstanceID != instanceID {
			continue
		}
		reportByPath := map[string]time.Time{}
		var reportAt time.Time
		for _, ah := range audits[a.ID] {
			if ah.ReportedAt.After(reportAt) {
				reportAt = ah.ReportedAt
			}
			if ah.Path != "" && ah.ReportedAt.After(reportByPath[ah.Path]) {
				reportByPath[ah.Path] = ah.ReportedAt
			}
		}
		h := agentHealth(a, audits[a.ID], now, drift, lang)
		for _, r := range h.Reasons {
			code, severity, ok := attentionAgentCode(r.Code)
			if !ok {
				continue
			}
			var last time.Time
			switch {
			case r.Code == health.CodeAgentOffline:
				last = a.LastSeenAt
			case !reportByPath[r.Path].IsZero():
				last = reportByPath[r.Path]
			case !reportAt.IsZero():
				last = reportAt
			default:
				last = a.LastSeenAt
			}
			instID := a.InstanceID
			name := names[instID]
			if name == "" {
				name = instID
			}
			items = append(items, store.AttentionItem{
				Kind: "agent", Code: code, Severity: severity,
				InstanceID: &instID, InstanceName: &name, Count: 1, LastAt: formatTimeValue(last),
			})
		}
	}

	store.SortAttentionItems(items)
	if len(items) > store.DashboardAttentionLimit {
		items = items[:store.DashboardAttentionLimit]
	}
	for _, it := range items {
		out.Items = append(out.Items, toDashboardAttentionItem(it))
	}
	return out, nil
}

func formatTimeValue(t time.Time) *time.Time {
	if t.IsZero() {
		return nil
	}
	return &t
}
