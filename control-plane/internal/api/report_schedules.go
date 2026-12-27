package api

import (
	"context"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/store"
)

// ReportScheduleStore is the scheduled report persistence the API needs.
type ReportScheduleStore interface {
	CreateReportSchedule(ctx context.Context, s store.ReportSchedule, now time.Time) (store.ReportSchedule, error)
	GetReportSchedule(ctx context.Context, id string) (store.ReportSchedule, error)
	ListReportSchedules(ctx context.Context) ([]store.ReportSchedule, error)
	UpdateReportSchedule(ctx context.Context, s store.ReportSchedule) (store.ReportSchedule, error)
	DeleteReportSchedule(ctx context.Context, id string) error
}

type reportScheduleRequest struct {
	Name       *string                 `json:"name"`
	Kind       *string                 `json:"kind"`
	InstanceID optionalField[string]   `json:"instance_id"`
	Range      *string                 `json:"range"`
	Cadence    *string                 `json:"cadence"`
	Weekday    optionalField[int]      `json:"weekday"`
	TimeOfDay  *string                 `json:"time_of_day"`
	Format     *string                 `json:"format"`
	ChannelIDs optionalField[[]string] `json:"channel_ids"`
	Enabled    *bool                   `json:"enabled"`
	Principal  optionalField[string]   `json:"principal"`
	Preset     optionalField[string]   `json:"preset"`
}

func (r reportScheduleRequest) channelIDs() []string {
	if !r.ChannelIDs.set || r.ChannelIDs.value == nil {
		return []string{}
	}
	return *r.ChannelIDs.value
}

type reportScheduleResponse struct {
	ID         string   `json:"id"`
	Name       string   `json:"name"`
	Kind       string   `json:"kind"`
	InstanceID string   `json:"instance_id"`
	Range      string   `json:"range"`
	Cadence    string   `json:"cadence"`
	Weekday    *int     `json:"weekday"`
	TimeOfDay  string   `json:"time_of_day"`
	Format     string   `json:"format"`
	ChannelIDs []string `json:"channel_ids"`
	Enabled    bool     `json:"enabled"`
	LastRunAt  *string  `json:"last_run_at"`
	LastStatus string   `json:"last_status"`
	LastFile   string   `json:"last_file"`
	Principal  string   `json:"principal,omitempty"`
	Preset     string   `json:"preset,omitempty"`
	CreatedAt  string   `json:"created_at"`
	CreatedBy  string   `json:"created_by"`
	UpdatedAt  string   `json:"updated_at"`
}

func toReportScheduleResponse(s store.ReportSchedule) reportScheduleResponse {
	ids := s.ChannelIDs
	if ids == nil {
		ids = []string{}
	}
	var lastRun *string
	if s.LastRunAt != nil {
		lastRun = formatTimePtr(*s.LastRunAt)
	}
	return reportScheduleResponse{
		ID: s.ID, Name: s.Name, Kind: s.Kind, InstanceID: s.InstanceID, Range: s.Range,
		Cadence: s.Cadence, Weekday: s.Weekday, TimeOfDay: s.TimeOfDay, Format: s.Format,
		ChannelIDs: ids, Enabled: s.Enabled, LastRunAt: lastRun, LastStatus: s.LastStatus,
		LastFile: s.LastFile, Principal: s.Principal, Preset: s.Preset,
		CreatedAt: formatTime(s.CreatedAt), CreatedBy: s.CreatedBy, UpdatedAt: formatTime(s.UpdatedAt),
	}
}

func (s *server) reportScheduleErr(w http.ResponseWriter, err error, logMsg, id string) {
	switch {
	case errors.Is(err, store.ErrInvalidReportSchedule):
		writeError(w, http.StatusBadRequest, err.Error())
	case errors.Is(err, store.ErrReportScheduleNotFound):
		writeError(w, http.StatusNotFound, "report schedule not found")
	default:
		s.internalError(w, logMsg, err, "schedule_id", id)
	}
}

func validateReportScheduleSelectors(w http.ResponseWriter, sc store.ReportSchedule) bool {
	kind := strings.TrimSpace(sc.Kind)
	if strings.TrimSpace(sc.Principal) != "" || kind == store.ReportScheduleKindPrincipal {
		p := strings.TrimSpace(sc.Principal)
		if p == "" {
			p = "*"
		}
		if err := reports.ValidatePrincipal(p); err != nil {
			writeError(w, http.StatusBadRequest, err.Error())
			return false
		}
	}
	if strings.TrimSpace(sc.Preset) != "" || kind == store.ReportScheduleKindRisk {
		p := strings.TrimSpace(sc.Preset)
		if p == "" {
			p = "brute_force_success"
		}
		if err := reports.ValidatePreset(p); err != nil {
			writeError(w, http.StatusBadRequest, err.Error())
			return false
		}
	}
	return true
}

func (s *server) checkScheduleChannels(w http.ResponseWriter, r *http.Request, ids []string) bool {
	for _, id := range ids {
		if _, err := s.store.GetNotificationChannel(r.Context(), id); err != nil {
			if errors.Is(err, store.ErrChannelNotFound) {
				writeError(w, http.StatusBadRequest, "channel_ids must reference existing notification channels")
			} else {
				s.internalError(w, "get notification channel failed", err, "channel_id", id)
			}
			return false
		}
	}
	return true
}

func (s *server) handleReportSchedules(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		list, err := s.store.ListReportSchedules(r.Context())
		if err != nil {
			s.internalError(w, "list report schedules failed", err)
			return
		}
		out := make([]reportScheduleResponse, 0, len(list))
		for _, sc := range list {
			out = append(out, toReportScheduleResponse(sc))
		}
		writeJSON(w, http.StatusOK, out)
	case http.MethodPost:
		var req reportScheduleRequest
		if !decodeJSONBody(w, r, &req) {
			return
		}
		ids := req.channelIDs()
		if !s.checkScheduleChannels(w, r, ids) {
			return
		}
		sc := store.ReportSchedule{
			Name: valueOr(req.Name), Kind: valueOr(req.Kind), Range: valueOr(req.Range),
			Cadence: valueOr(req.Cadence), TimeOfDay: valueOr(req.TimeOfDay), Format: valueOr(req.Format),
			ChannelIDs: ids, Enabled: true, CreatedBy: actorName(r),
		}
		if req.InstanceID.set && req.InstanceID.value != nil {
			sc.InstanceID = *req.InstanceID.value
		}
		if req.Weekday.set {
			sc.Weekday = req.Weekday.value
		}
		if req.Enabled != nil {
			sc.Enabled = *req.Enabled
		}
		if req.Principal.set && req.Principal.value != nil {
			sc.Principal = *req.Principal.value
		}
		if req.Preset.set && req.Preset.value != nil {
			sc.Preset = *req.Preset.value
		}
		if !validateReportScheduleSelectors(w, sc) {
			return
		}
		created, err := s.store.CreateReportSchedule(r.Context(), sc, s.now())
		if err != nil {
			s.reportScheduleErr(w, err, "create report schedule failed", "")
			return
		}
		s.publishSettings("report")
		s.log.Info("report schedule created", "schedule_id", created.ID)
		writeJSON(w, http.StatusCreated, toReportScheduleResponse(created))
	default:
		methodNotAllowed(w, "GET, POST")
	}
}

func valueOr(p *string) string {
	if p == nil {
		return ""
	}
	return *p
}

func (s *server) handleReportScheduleByID(w http.ResponseWriter, r *http.Request) {
	rest := strings.TrimPrefix(r.URL.Path, "/api/report-schedules/")
	if rest == "" {
		s.handleNotFound(w, r)
		return
	}
	if id, sub, nested := strings.Cut(rest, "/"); nested {
		if id == "" || sub != "latest" {
			s.handleNotFound(w, r)
			return
		}
		s.handleReportScheduleLatest(w, r, id)
		return
	}
	id := rest
	switch r.Method {
	case http.MethodPut:
		s.updateReportSchedule(w, r, id)
	case http.MethodDelete:
		if err := s.store.DeleteReportSchedule(r.Context(), id); err != nil {
			s.reportScheduleErr(w, err, "delete report schedule failed", id)
			return
		}
		s.publishSettings("report")
		s.log.Info("report schedule deleted", "schedule_id", id)
		w.WriteHeader(http.StatusNoContent)
	default:
		methodNotAllowed(w, "PUT, DELETE")
	}
}

func (s *server) updateReportSchedule(w http.ResponseWriter, r *http.Request, id string) {
	var req reportScheduleRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	sc, err := s.store.GetReportSchedule(r.Context(), id)
	if err != nil {
		s.reportScheduleErr(w, err, "get report schedule failed", id)
		return
	}
	if req.ChannelIDs.set {
		ids := req.channelIDs()
		if !s.checkScheduleChannels(w, r, ids) {
			return
		}
		sc.ChannelIDs = ids
	}
	if req.Name != nil {
		sc.Name = *req.Name
	}
	if req.Kind != nil {
		sc.Kind = *req.Kind
	}
	if req.InstanceID.set {
		if req.InstanceID.value == nil {
			sc.InstanceID = ""
		} else {
			sc.InstanceID = *req.InstanceID.value
		}
	}
	if req.Range != nil {
		sc.Range = *req.Range
	}
	if req.Cadence != nil {
		sc.Cadence = *req.Cadence
	}
	if req.Weekday.set {
		sc.Weekday = req.Weekday.value
	}
	if req.TimeOfDay != nil {
		sc.TimeOfDay = *req.TimeOfDay
	}
	if req.Format != nil {
		sc.Format = *req.Format
	}
	if req.Enabled != nil {
		sc.Enabled = *req.Enabled
	}
	if req.Principal.set {
		if req.Principal.value == nil {
			sc.Principal = ""
		} else {
			sc.Principal = *req.Principal.value
		}
	}
	if req.Preset.set {
		if req.Preset.value == nil {
			sc.Preset = ""
		} else {
			sc.Preset = *req.Preset.value
		}
	}
	if !validateReportScheduleSelectors(w, sc) {
		return
	}
	sc.UpdatedAt = s.now()
	updated, err := s.store.UpdateReportSchedule(r.Context(), sc)
	if err != nil {
		s.reportScheduleErr(w, err, "update report schedule failed", id)
		return
	}
	s.publishSettings("report")
	s.log.Info("report schedule updated", "schedule_id", id)
	writeJSON(w, http.StatusOK, toReportScheduleResponse(updated))
}

func (s *server) handleReportScheduleLatest(w http.ResponseWriter, r *http.Request, id string) {
	if r.Method != http.MethodGet {
		methodNotAllowed(w, http.MethodGet)
		return
	}
	sc, err := s.store.GetReportSchedule(r.Context(), id)
	if err != nil {
		s.reportScheduleErr(w, err, "get report schedule failed", id)
		return
	}
	if strings.TrimSpace(sc.LastFile) == "" {
		writeError(w, http.StatusNotFound, "report schedule has no generated report")
		return
	}
	data, err := os.ReadFile(sc.LastFile)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			writeError(w, http.StatusNotFound, "generated report file not found")
			return
		}
		s.internalError(w, "read generated report failed", err, "schedule_id", id)
		return
	}
	contentType := "application/octet-stream"
	switch strings.ToLower(filepath.Ext(sc.LastFile)) {
	case ".csv":
		contentType = "text/csv; charset=utf-8"
	case ".pdf":
		contentType = "application/pdf"
	}
	filename := filepath.Base(sc.LastFile)
	w.Header().Set("Content-Type", contentType)
	w.Header().Set("Content-Disposition", `attachment; filename="`+filename+`"`)
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(data)
}
