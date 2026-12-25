package api

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"mime"
	"net/http"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// ExclusionStore is the noise-exclusion persistence the API needs.
type ExclusionStore interface {
	CreateExclusion(ctx context.Context, r store.ExclusionRule, now time.Time) (store.ExclusionRule, error)
	ListExclusions(ctx context.Context, instanceID string) ([]store.ExclusionRule, error)
	UpdateExclusion(ctx context.Context, id string, p store.ExclusionPatch, now time.Time) (store.ExclusionRule, error)
	DeleteExclusion(ctx context.Context, id, actor string, now time.Time) error
	PreviewExclusion(ctx context.Context, rule store.ExclusionRule, instanceID, rng string, now time.Time) (store.ExclusionPreview, error)
	SuggestExclusions(ctx context.Context, instanceID, rng string, now time.Time) (store.ExclusionSuggestions, error)
	ExclusionOverview(ctx context.Context, instanceID, rng string, now time.Time) (store.ExclusionOverview, error)
}

type exclusionResponse struct {
	ID         string  `json:"id"`
	Scope      string  `json:"scope"`
	InstanceID *string `json:"instance_id"`
	Field      string  `json:"field"`
	Pattern    string  `json:"pattern"`
	Enabled    bool    `json:"enabled"`
	Note       string  `json:"note"`
	CreatedAt  string  `json:"created_at"`
	UpdatedAt  string  `json:"updated_at"`
	// ServerSide is kept for compatibility with older clients and is always
	// false: exclusion rules are applied only by the agent, never in the
	// SQL Server audit WHERE predicate.
	ServerSide bool `json:"server_side"`
	// Conditions always lists every condition; field and pattern are empty
	// when there are several.
	Conditions []store.ExclusionCondition `json:"conditions"`
	CreatedBy  string                     `json:"created_by"`
	UpdatedBy  string                     `json:"updated_by"`
}

func toExclusionResponse(r store.ExclusionRule) exclusionResponse {
	return exclusionResponse{
		ID: r.ID, Scope: r.Scope, InstanceID: r.InstanceID, Field: r.Field, Pattern: r.Pattern,
		Enabled: r.Enabled, Note: r.Note, CreatedAt: formatTime(r.CreatedAt), UpdatedAt: formatTime(r.UpdatedAt),
		ServerSide: false,
		Conditions: r.AllConditions(), CreatedBy: r.CreatedBy, UpdatedBy: r.UpdatedBy,
	}
}

type createExclusionRequest struct {
	Scope      string  `json:"scope"`
	InstanceID *string `json:"instance_id"`
	Field      string  `json:"field"`
	Pattern    string  `json:"pattern"`
	Enabled    *bool   `json:"enabled"`
	Note       string  `json:"note"`
	// Conditions replaces field and pattern.
	Conditions []store.ExclusionCondition `json:"conditions"`
}

type patchExclusionRequest struct {
	Pattern *string `json:"pattern"`
	Enabled *bool   `json:"enabled"`
	Note    *string `json:"note"`

	Conditions *[]store.ExclusionCondition `json:"conditions"`
}

type previewExclusionRequest struct {
	Field      string `json:"field"`
	Pattern    string `json:"pattern"`
	InstanceID string `json:"instance_id"`
	Range      string `json:"range"`

	Conditions []store.ExclusionCondition `json:"conditions"`
}

type exclusionConditionCountResponse struct {
	Field   string `json:"field"`
	Pattern string `json:"pattern"`
	Matched int64  `json:"matched"`
}

type exclusionEventResponse struct {
	ID              string  `json:"id"`
	OccurredAt      string  `json:"occurred_at"`
	InstanceID      string  `json:"instance_id"`
	Category        string  `json:"category"`
	Action          string  `json:"action"`
	Success         bool    `json:"success"`
	Principal       string  `json:"principal"`
	DatabaseName    *string `json:"database_name"`
	ObjectName      *string `json:"object_name"`
	ClientHost      *string `json:"client_host"`
	ApplicationName *string `json:"application_name"`
	HostName        *string `json:"host_name"`
}

type exclusionWarningResponse struct {
	Code     string   `json:"code"`
	Count    int64    `json:"count"`
	Accounts []string `json:"accounts,omitempty"`
	Fields   []string `json:"fields,omitempty"`
}

type exclusionAlarmRuleResponse struct {
	ID     string `json:"id"`
	Name   string `json:"name"`
	Events int64  `json:"events"`
}

type exclusionSampleResponse struct {
	Value string `json:"value"`
	Count int64  `json:"count"`
}

type previewExclusionResponse struct {
	Matched int64                     `json:"matched"`
	Total   int64                     `json:"total"`
	Range   string                    `json:"range"`
	Samples []exclusionSampleResponse `json:"samples"`

	Conditions []exclusionConditionCountResponse `json:"conditions"`
	Events     []exclusionEventResponse          `json:"events"`
	Warnings   []exclusionWarningResponse        `json:"warnings"`
	AlarmRules []exclusionAlarmRuleResponse      `json:"alarm_rules"`
	// Partial: the counts cover only the events since covered_from.
	Partial     bool   `json:"partial"`
	CoveredFrom string `json:"covered_from"`
}

type exclusionSuggestionResponse struct {
	Value    string `json:"value"`
	Count    int64  `json:"count"`
	Excluded bool   `json:"excluded"`
}

type exclusionSuggestionsResponse struct {
	Range  string                                   `json:"range"`
	Total  int64                                    `json:"total"`
	Fields map[string][]exclusionSuggestionResponse `json:"fields"`
}

// exclusionErr maps validation, range and not-found errors to 400/404 and
// anything else to 500.
func (s *server) exclusionErr(w http.ResponseWriter, err error, logMsg string, attrs ...any) {
	switch {
	case errors.Is(err, store.ErrInvalidExclusion):
		writeError(w, http.StatusBadRequest, err.Error())
	case errors.Is(err, store.ErrExclusionPreviewTooSlow):
		writeError(w, http.StatusUnprocessableEntity, err.Error())
	case errors.Is(err, store.ErrInvalidDashboardRange):
		writeError(w, http.StatusBadRequest, "range must be 24h, 7d or 30d")
	case errors.Is(err, store.ErrExclusionInstanceNotFound):
		writeError(w, http.StatusNotFound, "instance not found")
	case errors.Is(err, store.ErrExclusionNotFound):
		writeError(w, http.StatusNotFound, "exclusion rule not found")
	default:
		s.internalError(w, logMsg, err, attrs...)
	}
}

// Bodies over maxCreateBodyBytes are accepted only for a list of conditions.
// maxExclusionBodyBytes fits a rule with store.MaxExclusionParams conditions
// of the longest pattern.
const maxExclusionBodyBytes = 4 << 20

// decodeExclusionBody is decodeJSONBody with room for long condition lists;
// hasConditions reports whether v ended up with one.
func decodeExclusionBody(w http.ResponseWriter, r *http.Request, v any, hasConditions func() bool) bool {
	mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || mt != "application/json" {
		writeError(w, http.StatusUnsupportedMediaType, "content type must be application/json")
		return false
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxExclusionBodyBytes))
	if err == nil {
		dec := json.NewDecoder(bytes.NewReader(body))
		dec.DisallowUnknownFields()
		err = dec.Decode(v)
	}
	if err == nil && len(body) > maxCreateBodyBytes && !hasConditions() {
		err = &http.MaxBytesError{Limit: maxCreateBodyBytes}
	}
	if err != nil {
		var tooBig *http.MaxBytesError
		if errors.As(err, &tooBig) {
			writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
			return false
		}
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return false
	}
	return true
}

// actor names the authenticated caller, for the record of rule changes.
func actor(r *http.Request) string {
	p, _ := principalFrom(r)
	return p.user.Username
}

func (s *server) handleExclusions(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		rs, err := s.store.ListExclusions(r.Context(), r.URL.Query().Get("instance"))
		if err != nil {
			s.exclusionErr(w, err, "list exclusions failed")
			return
		}
		out := make([]exclusionResponse, 0, len(rs))
		for _, x := range rs {
			out = append(out, toExclusionResponse(x))
		}
		writeJSON(w, http.StatusOK, out)
	case http.MethodPost:
		s.handleCreateExclusion(w, r)
	default:
		methodNotAllowed(w, "GET, POST")
	}
}

func (s *server) handleCreateExclusion(w http.ResponseWriter, r *http.Request) {
	var req createExclusionRequest
	if !decodeExclusionBody(w, r, &req, func() bool { return len(req.Conditions) > 0 }) {
		return
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	rule, err := s.store.CreateExclusion(r.Context(), store.ExclusionRule{
		Scope: req.Scope, InstanceID: req.InstanceID, Field: req.Field, Pattern: req.Pattern,
		Conditions: req.Conditions, Enabled: enabled, Note: req.Note, CreatedBy: actor(r),
	}, time.Now())
	if err != nil {
		s.exclusionErr(w, err, "create exclusion failed")
		return
	}
	s.log.Info("exclusion rule created", "rule_id", rule.ID, "user", actor(r))
	writeJSON(w, http.StatusCreated, toExclusionResponse(rule))
}

type exclusionOverviewResponse struct {
	Range          string `json:"range"`
	ActiveRules    int    `json:"active_rules"`
	HiddenEvents   int64  `json:"hidden_events"`
	AffectedAlarms int    `json:"affected_alarms"`
	Partial        bool   `json:"partial"`
	CoveredFrom    string `json:"covered_from"`
}

func (s *server) handleExclusionOverview(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	rng := q.Get("range")
	if rng == "" {
		rng = store.DashboardRange24h
	}
	switch rng {
	case store.DashboardRange24h, store.DashboardRange7d, store.DashboardRange30d, store.DashboardRangeAll:
	default:
		writeError(w, http.StatusBadRequest, "range must be 24h, 7d, 30d or all")
		return
	}
	ov, err := s.store.ExclusionOverview(r.Context(), q.Get("instance_id"), rng, time.Now())
	if err != nil {
		s.exclusionErr(w, err, "exclusions overview failed")
		return
	}
	writeJSON(w, http.StatusOK, exclusionOverviewResponse{
		Range: ov.Range, ActiveRules: ov.ActiveRules, HiddenEvents: ov.HiddenEvents,
		AffectedAlarms: ov.AffectedAlarms, Partial: ov.Partial,
		CoveredFrom: ov.CoveredFrom.UTC().Format(time.RFC3339Nano),
	})
}

// handleExclusionSub serves /api/exclusions/preview, /suggestions, /overview and /{id}.
func (s *server) handleExclusionSub(w http.ResponseWriter, r *http.Request) {
	switch id := pathID(r, "/api/exclusions/"); id {
	case "":
		s.handleNotFound(w, r)
	case "preview":
		s.handleExclusionPreview(w, r)
	case "suggestions":
		s.handleExclusionSuggestions(w, r)
	case "overview":
		s.handleExclusionOverview(w, r)
	default:
		s.handleExclusionByID(w, r, id)
	}
}

func (s *server) handleExclusionByID(w http.ResponseWriter, r *http.Request, id string) {
	switch r.Method {
	case http.MethodPatch:
		var req patchExclusionRequest
		if !decodeExclusionBody(w, r, &req, func() bool { return req.Conditions != nil }) {
			return
		}
		if req.Pattern == nil && req.Conditions == nil && req.Enabled == nil && req.Note == nil {
			writeError(w, http.StatusBadRequest, "pattern, conditions, enabled or note is required")
			return
		}
		rule, err := s.store.UpdateExclusion(r.Context(), id, store.ExclusionPatch{
			Pattern: req.Pattern, Conditions: req.Conditions, Enabled: req.Enabled, Note: req.Note, Actor: actor(r),
		}, time.Now())
		if err != nil {
			s.exclusionErr(w, err, "update exclusion failed", "rule_id", id)
			return
		}
		s.log.Info("exclusion rule updated", "rule_id", id, "user", actor(r))
		writeJSON(w, http.StatusOK, toExclusionResponse(rule))
	case http.MethodDelete:
		if err := s.store.DeleteExclusion(r.Context(), id, actor(r), time.Now()); err != nil {
			s.exclusionErr(w, err, "delete exclusion failed", "rule_id", id)
			return
		}
		s.log.Info("exclusion rule deleted", "rule_id", id, "user", actor(r))
		w.WriteHeader(http.StatusNoContent)
	default:
		methodNotAllowed(w, "PATCH, DELETE")
	}
}

func (s *server) handleExclusionPreview(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	var req previewExclusionRequest
	if !decodeExclusionBody(w, r, &req, func() bool { return len(req.Conditions) > 0 }) {
		return
	}
	p, err := s.store.PreviewExclusion(r.Context(), store.ExclusionRule{Field: req.Field, Pattern: req.Pattern, Conditions: req.Conditions},
		req.InstanceID, req.Range, time.Now())
	if err != nil {
		s.exclusionErr(w, err, "preview exclusion failed")
		return
	}
	samples := make([]exclusionSampleResponse, 0, len(p.Samples))
	for _, x := range p.Samples {
		samples = append(samples, exclusionSampleResponse{Value: x.Value, Count: x.Count})
	}
	out := previewExclusionResponse{
		Matched: p.Matched, Total: p.Total, Range: p.Range, Samples: samples,
		Partial: p.Partial, CoveredFrom: p.CoveredFrom.UTC().Format(time.RFC3339Nano),
		Conditions: make([]exclusionConditionCountResponse, 0, len(p.Conditions)),
		Events:     make([]exclusionEventResponse, 0, len(p.Events)),
		Warnings:   make([]exclusionWarningResponse, 0, len(p.Warnings)),
		AlarmRules: make([]exclusionAlarmRuleResponse, 0, len(p.AlarmRules)),
	}
	for _, x := range p.Conditions {
		out.Conditions = append(out.Conditions, exclusionConditionCountResponse(x))
	}
	for _, e := range p.Events {
		var raw struct {
			HostName *string `json:"host_name"`
		}
		_ = json.Unmarshal([]byte(e.Raw), &raw) // no machine name when raw is not an object
		out.Events = append(out.Events, exclusionEventResponse{
			ID: e.ID, OccurredAt: formatTime(e.OccurredAt), InstanceID: e.InstanceID, Category: e.Category,
			Action: e.Action, Success: e.Success, Principal: e.Principal, DatabaseName: e.DatabaseName,
			ObjectName: e.ObjectName, ClientHost: e.ClientHost, ApplicationName: e.ApplicationName, HostName: raw.HostName,
		})
	}
	for _, x := range p.Warnings {
		out.Warnings = append(out.Warnings, exclusionWarningResponse(x))
	}
	for _, x := range p.AlarmRules {
		out.AlarmRules = append(out.AlarmRules, exclusionAlarmRuleResponse(x))
	}
	writeJSON(w, http.StatusOK, out)
}

func (s *server) handleExclusionSuggestions(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	sg, err := s.store.SuggestExclusions(r.Context(), q.Get("instance"), q.Get("range"), time.Now())
	if err != nil {
		s.exclusionErr(w, err, "suggest exclusions failed")
		return
	}
	fields := make(map[string][]exclusionSuggestionResponse, len(sg.Fields))
	for f, list := range sg.Fields {
		out := make([]exclusionSuggestionResponse, 0, len(list))
		for _, x := range list {
			out = append(out, exclusionSuggestionResponse{Value: x.Value, Count: x.Count, Excluded: x.Excluded})
		}
		fields[f] = out
	}
	writeJSON(w, http.StatusOK, exclusionSuggestionsResponse{Range: sg.Range, Total: sg.Total, Fields: fields})
}
