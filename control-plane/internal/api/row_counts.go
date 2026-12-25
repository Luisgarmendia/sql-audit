package api

import (
	"context"
	"database/sql"
	"errors"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

// RowCountStore is the row-counts toggle and derived link persistence the API
// needs.
type RowCountStore interface {
	ListRowCounts(ctx context.Context) ([]store.RowCountDatabase, error)
	SetRowCounts(ctx context.Context, instanceID, databaseName, by string, enabled bool, now time.Time) (store.RowCountDatabase, []string, error)
	QueryResultForEvent(ctx context.Context, e store.Event) (*store.QueryResult, error)
	AnnotateEventQueryResults(ctx context.Context, events []store.Event) (map[string]store.QueryResult, error)
}

type rowCountResponse struct {
	InstanceID    string  `json:"instance_id"`
	DatabaseName  string  `json:"database_name"`
	Enabled       bool    `json:"enabled"`
	EnabledAt     *string `json:"enabled_at"`
	ScriptApplied bool    `json:"script_applied"`
	LastBatchAt   *string `json:"last_batch_at"`
}

type rowCountsResponse struct {
	Items []rowCountResponse `json:"items"`
}

type rowCountPutResponse struct {
	rowCountResponse
	Categories []string `json:"categories"`
}

func toRowCountResponse(r store.RowCountDatabase) rowCountResponse {
	return rowCountResponse{
		InstanceID: r.InstanceID, DatabaseName: r.DatabaseName, Enabled: r.Enabled,
		EnabledAt: formatTimePtr(r.EnabledAt), ScriptApplied: r.ScriptApplied,
		LastBatchAt: formatTimePtrPtr(r.LastBatchAt),
	}
}

func formatTimePtrPtr(t *time.Time) *string {
	if t == nil {
		return nil
	}
	return formatTimePtr(*t)
}

// handleRowCounts serves GET /api/row-counts (viewer) and PUT /api/row-counts
// (admin).
func (s *server) handleRowCounts(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		items, err := s.store.ListRowCounts(r.Context())
		if err != nil {
			s.internalError(w, "list row counts failed", err)
			return
		}
		out := make([]rowCountResponse, 0, len(items))
		for _, item := range items {
			out = append(out, toRowCountResponse(item))
		}
		writeJSON(w, http.StatusOK, rowCountsResponse{Items: out})
	case http.MethodPut:
		var req struct {
			InstanceID   string `json:"instance_id"`
			DatabaseName string `json:"database_name"`
			Enabled      *bool  `json:"enabled"`
		}
		if !decodeJSONBody(w, r, &req) {
			return
		}
		if strings.TrimSpace(req.InstanceID) == "" || strings.TrimSpace(req.DatabaseName) == "" {
			writeError(w, http.StatusBadRequest, "instance_id and database_name are required")
			return
		}
		if req.Enabled == nil {
			writeError(w, http.StatusBadRequest, "enabled is required")
			return
		}
		if err := factory.ValidateRowCountDatabase(req.DatabaseName); err != nil {
			writeError(w, http.StatusBadRequest, err.Error())
			return
		}
		item, categories, err := s.store.SetRowCounts(r.Context(), req.InstanceID, req.DatabaseName, actorName(r), *req.Enabled, s.now())
		switch {
		case errors.Is(err, store.ErrRowCountsDMLRequired):
			s.log.Warn("row counts enable refused", "instance_id", req.InstanceID, "database_name", req.DatabaseName, "error", err)
			writeError(w, http.StatusConflict, store.ErrRowCountsDMLRequired.Error())
			return
		case errors.Is(err, store.ErrRowCountsInstanceNotFound):
			writeError(w, http.StatusNotFound, "instance not found")
			return
		case err != nil:
			s.internalError(w, "set row counts failed", err, "instance_id", req.InstanceID, "database_name", req.DatabaseName)
			return
		}
		resp := rowCountPutResponse{rowCountResponse: toRowCountResponse(item), Categories: categories}
		if resp.Categories == nil {
			resp.Categories = []string{}
		}
		writeJSON(w, http.StatusOK, resp)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

// handleRowCountsScript serves GET /api/row-counts/script (admin only).
func (s *server) handleRowCountsScript(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	instanceID, database := strings.TrimSpace(q.Get("instance_id")), strings.TrimSpace(q.Get("database_name"))
	if instanceID == "" || database == "" {
		writeError(w, http.StatusBadRequest, "instance_id and database_name are required")
		return
	}
	if err := factory.ValidateRowCountDatabase(database); err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	inst, err := s.store.GetInstance(r.Context(), instanceID)
	if errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "instance not found")
		return
	}
	if err != nil {
		s.internalError(w, "get instance failed", err, "instance_id", instanceID)
		return
	}
	script, err := factory.GenerateRowCountsScript(inst, database, s.now())
	var ve *factory.ValidationError
	switch {
	case errors.As(err, &ve):
		writeError(w, http.StatusBadRequest, ve.Error())
		return
	case err != nil:
		s.internalError(w, "generate row counts script failed", err, "instance_id", instanceID)
		return
	}
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	if q.Get("download") == "1" {
		w.Header().Set("Content-Disposition", `attachment; filename="sqlaudit-`+instanceID+`-row-counts.sql"`)
	}
	_, _ = w.Write([]byte(script))
}
