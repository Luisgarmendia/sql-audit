package api

import (
	"context"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/reports"
)

// TimeZoneStore is the platform time zone persistence the API needs.
type TimeZoneStore interface {
	LoadTimeZone(ctx context.Context) (string, error)
	SaveTimeZone(ctx context.Context, name string) error
}

type offsetPeriodResponse struct {
	From          string `json:"from"`
	OffsetSeconds int    `json:"offset_seconds"`
	Abbreviation  string `json:"abbreviation"`
}

type timezoneResponse struct {
	Timezone    string                 `json:"timezone"`
	OffsetsFrom string                 `json:"offsets_from"`
	OffsetsTo   string                 `json:"offsets_to"`
	Periods     []offsetPeriodResponse `json:"periods"`
}

type timezoneRequest struct {
	Timezone string `json:"timezone"`
}

// handleTimezone serves the platform time zone: every role reads it, the route
// policy leaves writes to admins.
func (s *server) handleTimezone(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		loc, zone, err := reports.PlatformLocation(r.Context(), s.store, s.log)
		if err != nil {
			s.internalError(w, "load platform time zone failed", err)
			return
		}
		writeJSON(w, http.StatusOK, s.timezoneView(loc, zone))
	case http.MethodPut:
		var req timezoneRequest
		if !decodeStrict(w, r, &req, false) {
			return
		}
		name := strings.TrimSpace(req.Timezone)
		loc, zone, err := reports.Location(name)
		// Location reads an empty name as the default; a write must name one.
		if err != nil || name == "" {
			writeError(w, http.StatusBadRequest, "timezone must be a valid IANA time zone")
			return
		}
		if err := s.store.SaveTimeZone(r.Context(), zone); err != nil {
			s.internalError(w, "save platform time zone failed", err)
			return
		}
		s.publishSettings("timezone")
		s.log.Info("platform time zone updated", "timezone", zone)
		writeJSON(w, http.StatusOK, s.timezoneView(loc, zone))
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

func (s *server) timezoneView(loc *time.Location, zone string) timezoneResponse {
	now := time.Now()
	if s.now != nil {
		now = s.now()
	}
	from, to := reports.OffsetSpan(now)
	out := timezoneResponse{Timezone: zone, OffsetsFrom: formatTime(from), OffsetsTo: formatTime(to)}
	for _, p := range reports.OffsetPeriods(loc, from, to) {
		out.Periods = append(out.Periods, offsetPeriodResponse{
			From: formatTime(p.From), OffsetSeconds: p.OffsetSeconds, Abbreviation: p.Abbreviation,
		})
	}
	return out
}

// requestZone resolves the timezone parameter of a report or decisions
// request: the platform setting when the request names none.
func (s *server) requestZone(ctx context.Context, name string) (*time.Location, string, error) {
	if strings.TrimSpace(name) != "" {
		loc, zone, err := reports.Location(name)
		if err != nil {
			return nil, "", reportInput(err)
		}
		return loc, zone, nil
	}
	return reports.PlatformLocation(ctx, s.store, s.log)
}

type timezoneListItem struct {
	Name          string `json:"name"`
	OffsetSeconds int    `json:"offset_seconds"`
}

// handleTimezones lists the zones the platform setting can be picked from, with
// their offset now.
func (s *server) handleTimezones(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	_, current, err := reports.PlatformLocation(r.Context(), s.store, s.log)
	if err != nil {
		s.internalError(w, "load platform time zone failed", err)
		return
	}
	now := s.now()
	names := reports.TimeZoneNames(current)
	out := make([]timezoneListItem, 0, len(names))
	for _, name := range names {
		loc, err := time.LoadLocation(name)
		if err != nil {
			s.internalError(w, "load listed time zone failed", err)
			return
		}
		_, offset := now.In(loc).Zone()
		out = append(out, timezoneListItem{Name: name, OffsetSeconds: offset})
	}
	writeJSON(w, http.StatusOK, out)
}
