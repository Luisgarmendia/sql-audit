package api

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// MaintenanceWindowStore is the maintenance window persistence the API needs.
type MaintenanceWindowStore interface {
	CreateMaintenanceWindow(ctx context.Context, w store.MaintenanceWindow, now time.Time) (store.MaintenanceWindow, error)
	GetMaintenanceWindow(ctx context.Context, id string) (store.MaintenanceWindow, error)
	ListMaintenanceWindows(ctx context.Context) ([]store.MaintenanceWindow, error)
	UpdateMaintenanceWindow(ctx context.Context, w store.MaintenanceWindow) (store.MaintenanceWindow, error)
	DeleteMaintenanceWindow(ctx context.Context, id string) error
}

type maintenanceWindowRequest struct {
	InstanceID optionalField[string] `json:"instance_id"`
	StartsAt   *string               `json:"starts_at"`
	EndsAt     *string               `json:"ends_at"`
	Note       *string               `json:"note"`
}

type maintenanceWindowResponse struct {
	ID         string  `json:"id"`
	InstanceID *string `json:"instance_id"`
	StartsAt   string  `json:"starts_at"`
	EndsAt     string  `json:"ends_at"`
	Note       string  `json:"note"`
	CreatedBy  string  `json:"created_by"`
	CreatedAt  string  `json:"created_at"`
	Active     bool    `json:"active"`
}

func (s *server) toMaintenanceWindowResponse(w store.MaintenanceWindow) maintenanceWindowResponse {
	now := s.now().UTC()
	return maintenanceWindowResponse{
		ID: w.ID, InstanceID: w.InstanceID, StartsAt: formatTime(w.StartsAt), EndsAt: formatTime(w.EndsAt),
		Note: w.Note, CreatedBy: w.CreatedBy, CreatedAt: formatTime(w.CreatedAt),
		Active: !now.Before(w.StartsAt) && now.Before(w.EndsAt),
	}
}

func (s *server) maintenanceErr(w http.ResponseWriter, err error, logMsg, id string) {
	switch {
	case errors.Is(err, store.ErrInvalidMaintenanceWindow):
		writeError(w, http.StatusBadRequest, err.Error())
	case errors.Is(err, store.ErrMaintenanceWindowNotFound):
		writeError(w, http.StatusNotFound, "maintenance window not found")
	default:
		s.internalError(w, logMsg, err, "window_id", id)
	}
}

func parseWindowTime(name string, p *string) (time.Time, bool) {
	if p == nil || strings.TrimSpace(*p) == "" {
		return time.Time{}, false
	}
	t, err := time.Parse(time.RFC3339, strings.TrimSpace(*p))
	if err != nil {
		return time.Time{}, false
	}
	return t.UTC(), true
}

func (s *server) handleMaintenanceWindows(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		list, err := s.store.ListMaintenanceWindows(r.Context())
		if err != nil {
			s.internalError(w, "list maintenance windows failed", err)
			return
		}
		out := make([]maintenanceWindowResponse, 0, len(list))
		for _, win := range list {
			out = append(out, s.toMaintenanceWindowResponse(win))
		}
		writeJSON(w, http.StatusOK, out)
	case http.MethodPost:
		var req maintenanceWindowRequest
		if !decodeJSONBody(w, r, &req) {
			return
		}
		start, ok := parseWindowTime("starts_at", req.StartsAt)
		if !ok {
			writeError(w, http.StatusBadRequest, "starts_at must be RFC3339")
			return
		}
		end, ok := parseWindowTime("ends_at", req.EndsAt)
		if !ok {
			writeError(w, http.StatusBadRequest, "ends_at must be RFC3339")
			return
		}
		win := store.MaintenanceWindow{StartsAt: start, EndsAt: end, CreatedBy: actorName(r)}
		if req.InstanceID.set && req.InstanceID.value != nil {
			v := *req.InstanceID.value
			win.InstanceID = &v
		}
		if req.Note != nil {
			win.Note = *req.Note
		}
		created, err := s.store.CreateMaintenanceWindow(r.Context(), win, s.now())
		if err != nil {
			s.maintenanceErr(w, err, "create maintenance window failed", "")
			return
		}
		s.log.Info("maintenance window created", "window_id", created.ID)
		writeJSON(w, http.StatusCreated, s.toMaintenanceWindowResponse(created))
	default:
		methodNotAllowed(w, "GET, POST")
	}
}

func (s *server) handleMaintenanceWindowByID(w http.ResponseWriter, r *http.Request) {
	id := strings.TrimPrefix(r.URL.Path, "/api/maintenance-windows/")
	if id == "" || strings.Contains(id, "/") {
		s.handleNotFound(w, r)
		return
	}
	switch r.Method {
	case http.MethodPut:
		var req maintenanceWindowRequest
		if !decodeJSONBody(w, r, &req) {
			return
		}
		win, err := s.store.GetMaintenanceWindow(r.Context(), id)
		if err != nil {
			s.maintenanceErr(w, err, "get maintenance window failed", id)
			return
		}
		if req.InstanceID.set {
			if req.InstanceID.value == nil || strings.TrimSpace(*req.InstanceID.value) == "" {
				win.InstanceID = nil
			} else {
				v := strings.TrimSpace(*req.InstanceID.value)
				win.InstanceID = &v
			}
		}
		if req.StartsAt != nil {
			start, ok := parseWindowTime("starts_at", req.StartsAt)
			if !ok {
				writeError(w, http.StatusBadRequest, "starts_at must be RFC3339")
				return
			}
			win.StartsAt = start
		}
		if req.EndsAt != nil {
			end, ok := parseWindowTime("ends_at", req.EndsAt)
			if !ok {
				writeError(w, http.StatusBadRequest, "ends_at must be RFC3339")
				return
			}
			win.EndsAt = end
		}
		if req.Note != nil {
			win.Note = *req.Note
		}
		updated, err := s.store.UpdateMaintenanceWindow(r.Context(), win)
		if err != nil {
			s.maintenanceErr(w, err, "update maintenance window failed", id)
			return
		}
		s.log.Info("maintenance window updated", "window_id", id)
		writeJSON(w, http.StatusOK, s.toMaintenanceWindowResponse(updated))
	case http.MethodDelete:
		if err := s.store.DeleteMaintenanceWindow(r.Context(), id); err != nil {
			s.maintenanceErr(w, err, "delete maintenance window failed", id)
			return
		}
		s.log.Info("maintenance window deleted", "window_id", id)
		w.WriteHeader(http.StatusNoContent)
	default:
		methodNotAllowed(w, "PUT, DELETE")
	}
}
