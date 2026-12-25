package api

import (
	"context"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// BaselineStore is the baseline persistence the API needs.
type BaselineStore interface {
	BaselineItems(ctx context.Context, instanceID, section, databaseName string) ([]store.BaselineItem, error)
	BaselineChanges(ctx context.Context, instanceID string, from, to time.Time) ([]store.BaselineChange, error)
	InstancesWithBaseline(ctx context.Context) (map[string]bool, error)
	BaselineIncidentChanges(ctx context.Context, incidentID string) ([]store.BaselineChange, error)
	ConfigIncidentChanges(ctx context.Context, r store.AlarmRule, inc store.Incident, now time.Time) ([]store.BaselineChange, error)
}

type baselineItemResponse struct {
	InstanceID   string `json:"instance_id"`
	Section      string `json:"section"`
	DatabaseName string `json:"database_name"`
	Key          string `json:"key"`
	Value        string `json:"value"`
	UpdatedAt    string `json:"updated_at"`
}

type baselineChangeResponse struct {
	ID           int64   `json:"id"`
	InstanceID   string  `json:"instance_id"`
	DetectedAt   string  `json:"detected_at"`
	Section      string  `json:"section"`
	DatabaseName string  `json:"database_name"`
	Key          string  `json:"key"`
	Before       *string `json:"before"`
	After        *string `json:"after"`
	Rollback     *string `json:"rollback"`
}

type incidentChangeResponse struct {
	ID           int64   `json:"id"`
	DetectedAt   string  `json:"detected_at"`
	Section      string  `json:"section"`
	DatabaseName string  `json:"database_name"`
	Key          string  `json:"key"`
	Before       *string `json:"before"`
	After        *string `json:"after"`
	Rollback     *string `json:"rollback"`
}

func changeRollback(c store.BaselineChange) *string {
	if c.Rollback != nil {
		return c.Rollback
	}
	return store.BaselineRollback(c.Section, c.DatabaseName, c.Key, c.Before, c.After)
}

func toBaselineChangeResponse(c store.BaselineChange) baselineChangeResponse {
	return baselineChangeResponse{
		ID: c.ID, InstanceID: c.InstanceID, DetectedAt: formatTime(c.DetectedAt),
		Section: c.Section, DatabaseName: c.DatabaseName, Key: c.Key,
		Before: c.Before, After: c.After,
		Rollback: changeRollback(c),
	}
}

func toIncidentChangeResponse(c store.BaselineChange) incidentChangeResponse {
	return incidentChangeResponse{
		ID: c.ID, DetectedAt: formatTime(c.DetectedAt), Section: c.Section,
		DatabaseName: c.DatabaseName, Key: c.Key, Before: c.Before, After: c.After,
		Rollback: changeRollback(c),
	}
}

var baselineSectionNames = "server_config, server_permissions, server_roles, logins, databases, db_permissions, db_roles, db_principals"

var baselineRanges = map[string]time.Duration{
	"1h":  time.Hour,
	"24h": 24 * time.Hour,
	"7d":  7 * 24 * time.Hour,
	"30d": 30 * 24 * time.Hour,
}

func (s *server) handleBaseline(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	section := strings.TrimSpace(q.Get("section"))
	if section != "" && !store.BaselineSections[section] {
		writeError(w, http.StatusBadRequest, "section must be one of "+baselineSectionNames)
		return
	}
	items, err := s.store.BaselineItems(r.Context(), q.Get("instance_id"), section, q.Get("database_name"))
	if err != nil {
		s.internalError(w, "list baseline items failed", err)
		return
	}
	out := make([]baselineItemResponse, 0, len(items))
	for _, it := range items {
		out = append(out, baselineItemResponse{
			InstanceID: it.InstanceID, Section: it.Section, DatabaseName: it.DatabaseName,
			Key: it.Key, Value: it.Value, UpdatedAt: formatTime(it.UpdatedAt),
		})
	}
	writeJSON(w, http.StatusOK, out)
}

func (s *server) handleBaselineChanges(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	rng := q.Get("range")
	if rng == "" {
		rng = "24h"
	}
	to := s.now().UTC()
	var from time.Time
	if rng == "all" {
		from = time.Time{}
	} else {
		span, ok := baselineRanges[rng]
		if !ok {
			writeError(w, http.StatusBadRequest, "range must be 1h, 24h, 7d, 30d or all")
			return
		}
		from = to.Add(-span)
	}
	changes, err := s.store.BaselineChanges(r.Context(), q.Get("instance_id"), from, to)
	if err != nil {
		s.internalError(w, "list baseline changes failed", err)
		return
	}
	out := make([]baselineChangeResponse, 0, len(changes))
	for _, c := range changes {
		out = append(out, toBaselineChangeResponse(c))
	}
	writeJSON(w, http.StatusOK, out)
}
