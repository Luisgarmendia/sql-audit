package api

import (
	"context"
	"errors"
	"net/http"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// ExclusionStore is the noise-exclusion persistence the API needs.
type ExclusionStore interface {
	CreateExclusion(ctx context.Context, r store.ExclusionRule, now time.Time) (store.ExclusionRule, error)
	ListExclusions(ctx context.Context, instanceID string) ([]store.ExclusionRule, error)
	UpdateExclusion(ctx context.Context, id string, p store.ExclusionPatch, now time.Time) (store.ExclusionRule, error)
	DeleteExclusion(ctx context.Context, id string) error
	PreviewExclusion(ctx context.Context, field, pattern, instanceID, rng string, now time.Time) (store.ExclusionPreview, error)
	SuggestExclusions(ctx context.Context, instanceID, rng string, now time.Time) (store.ExclusionSuggestions, error)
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
	// ServerSide is true when the server-audit script can apply the rule in
	// the SQL Server audit WHERE predicate.
	ServerSide bool `json:"server_side"`
}

func toExclusionResponse(r store.ExclusionRule) exclusionResponse {
	return exclusionResponse{
		ID: r.ID, Scope: r.Scope, InstanceID: r.InstanceID, Field: r.Field, Pattern: r.Pattern,
		Enabled: r.Enabled, Note: r.Note, CreatedAt: formatTime(r.CreatedAt), UpdatedAt: formatTime(r.UpdatedAt),
		ServerSide: store.ServerSideExclusionField(r.Field),
	}
}

type createExclusionRequest struct {
	Scope      string  `json:"scope"`
	InstanceID *string `json:"instance_id"`
	Field      string  `json:"field"`
	Pattern    string  `json:"pattern"`
	Enabled    *bool   `json:"enabled"`
	Note       string  `json:"note"`
}

type patchExclusionRequest struct {
	Pattern *string `json:"pattern"`
	Enabled *bool   `json:"enabled"`
	Note    *string `json:"note"`
}

type previewExclusionRequest struct {
	Field      string `json:"field"`
	Pattern    string `json:"pattern"`
	InstanceID string `json:"instance_id"`
	Range      string `json:"range"`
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
	if !decodeJSONBody(w, r, &req) {
		return
	}
	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}
	rule, err := s.store.CreateExclusion(r.Context(), store.ExclusionRule{
		Scope: req.Scope, InstanceID: req.InstanceID, Field: req.Field, Pattern: req.Pattern,
		Enabled: enabled, Note: req.Note,
	}, time.Now())
	if err != nil {
		s.exclusionErr(w, err, "create exclusion failed")
		return
	}
	s.log.Info("exclusion rule created", "rule_id", rule.ID)
	writeJSON(w, http.StatusCreated, toExclusionResponse(rule))
}

// handleExclusionSub serves /api/exclusions/preview, /suggestions and /{id}.
func (s *server) handleExclusionSub(w http.ResponseWriter, r *http.Request) {
	switch id := pathID(r, "/api/exclusions/"); id {
	case "":
		s.handleNotFound(w, r)
	case "preview":
		s.handleExclusionPreview(w, r)
	case "suggestions":
		s.handleExclusionSuggestions(w, r)
	default:
		s.handleExclusionByID(w, r, id)
	}
}

func (s *server) handleExclusionByID(w http.ResponseWriter, r *http.Request, id string) {
	switch r.Method {
	case http.MethodPatch:
		var req patchExclusionRequest
		if !decodeJSONBody(w, r, &req) {
			return
		}
		if req.Pattern == nil && req.Enabled == nil && req.Note == nil {
			writeError(w, http.StatusBadRequest, "pattern, enabled or note is required")
			return
		}
		rule, err := s.store.UpdateExclusion(r.Context(), id, store.ExclusionPatch{
			Pattern: req.Pattern, Enabled: req.Enabled, Note: req.Note,
		}, time.Now())
		if err != nil {
			s.exclusionErr(w, err, "update exclusion failed", "rule_id", id)
			return
		}
		writeJSON(w, http.StatusOK, toExclusionResponse(rule))
	case http.MethodDelete:
		if err := s.store.DeleteExclusion(r.Context(), id); err != nil {
			s.exclusionErr(w, err, "delete exclusion failed", "rule_id", id)
			return
		}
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
	if !decodeJSONBody(w, r, &req) {
		return
	}
	p, err := s.store.PreviewExclusion(r.Context(), req.Field, req.Pattern, req.InstanceID, req.Range, time.Now())
	if err != nil {
		s.exclusionErr(w, err, "preview exclusion failed")
		return
	}
	samples := make([]exclusionSampleResponse, 0, len(p.Samples))
	for _, x := range p.Samples {
		samples = append(samples, exclusionSampleResponse{Value: x.Value, Count: x.Count})
	}
	writeJSON(w, http.StatusOK, previewExclusionResponse{Matched: p.Matched, Total: p.Total, Range: p.Range, Samples: samples})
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
