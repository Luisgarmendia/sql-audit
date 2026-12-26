package api

import (
	"errors"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

// maxConsultDays is the widest day range one consult may load.
const maxConsultDays = 31

type consultRequest struct {
	FromDay string `json:"from_day"`
	ToDay   string `json:"to_day"`
}

type consultUnit struct {
	Day     string `json:"day"`
	Segment int    `json:"segment"`
	Rows    int64  `json:"rows"`
}

type consultResponse struct {
	Session string `json:"session"`
	// Archived is always true: the data comes from the cold archive.
	Archived           bool          `json:"archived"`
	FromDay            string        `json:"from_day"`
	ToDay              string        `json:"to_day"`
	Rows               int64         `json:"rows"`
	Units              []consultUnit `json:"units"`
	ExpiresAt          string        `json:"expires_at"`
	IdleTimeoutSeconds int           `json:"idle_timeout_seconds"`
}

// consultEventsResponse is the /api/events page plus the archived-data label.
type consultEventsResponse struct {
	eventsResponse
	Archived bool   `json:"archived"`
	Session  string `json:"session"`
}

func parseConsultDay(v string) (time.Time, bool) {
	t, err := time.Parse("2006-01-02", v)
	return t, err == nil && t.Format("2006-01-02") == v
}

// handleArchiveConsult serves POST /api/archive/consult: it verifies the
// archive files of the day range and loads them read-only into a temporary
// database, answering with a session id.
func (s *server) handleArchiveConsult(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	if s.consult == nil {
		writeError(w, http.StatusServiceUnavailable, "archive consult is not available: no data directory")
		return
	}
	var req consultRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	if req.FromDay == "" || req.ToDay == "" {
		writeError(w, http.StatusBadRequest, "from_day and to_day are required")
		return
	}
	from, okFrom := parseConsultDay(req.FromDay)
	to, okTo := parseConsultDay(req.ToDay)
	switch {
	case !okFrom || !okTo:
		writeError(w, http.StatusBadRequest, "from_day and to_day must be YYYY-MM-DD")
		return
	case to.Before(from):
		writeError(w, http.StatusBadRequest, "to_day must not be before from_day")
		return
	case int(to.Sub(from).Hours()/24)+1 > maxConsultDays:
		writeError(w, http.StatusBadRequest, "at most 31 days can be consulted per request")
		return
	}
	units, err := s.store.ArchiveUnitsInRange(r.Context(), req.FromDay, req.ToDay)
	if err != nil {
		s.internalError(w, "list archive units failed", err)
		return
	}
	var sources []archive.Source
	for _, u := range units {
		// A day that never produced files (failed export, rows still in the
		// database) has nothing to load.
		if u.Status == store.ArchiveStatusFailed && u.Rows == 0 {
			continue
		}
		sources = append(sources, archive.Source{Dest: archive.DestOf(u.Path), Day: u.Day, Segment: u.Seq, WantSHA256: u.SHA256})
	}
	if len(sources) == 0 {
		writeError(w, http.StatusNotFound, "no archived days between "+req.FromDay+" and "+req.ToDay)
		return
	}
	key := s.archiveKey(w)
	if key == nil {
		return
	}
	info, err := s.consult.Create(r.Context(), archive.CreateParams{From: req.FromDay, To: req.ToDay, Units: sources, Pub: key.Public()})
	var verr *archive.VerifyError
	switch {
	case errors.Is(err, archive.ErrTooManySessions):
		writeError(w, http.StatusTooManyRequests, err.Error())
		return
	case errors.As(err, &verr), errors.Is(err, archive.ErrTooLarge):
		writeError(w, http.StatusUnprocessableEntity, err.Error())
		return
	case err != nil:
		s.internalError(w, "archive consult failed", err)
		return
	}
	resp := consultResponse{Session: info.ID, Archived: true, FromDay: info.From, ToDay: info.To, Rows: info.Rows,
		Units: make([]consultUnit, 0, len(info.Units)), ExpiresAt: formatTime(info.ExpiresAt), IdleTimeoutSeconds: int(archive.DefaultIdleTimeout / time.Second)}
	for _, u := range info.Units {
		resp.Units = append(resp.Units, consultUnit{Day: u.Day, Segment: u.Segment, Rows: u.Rows})
	}
	writeJSON(w, http.StatusCreated, resp)
}

// handleArchiveConsultSub serves GET /api/archive/consult/{session}/events and
// DELETE /api/archive/consult/{session}.
func (s *server) handleArchiveConsultSub(w http.ResponseWriter, r *http.Request) {
	id, rest, _ := strings.Cut(strings.TrimPrefix(r.URL.Path, "/api/archive/consult/"), "/")
	if id == "" || s.consult == nil || (rest != "" && rest != "events") {
		s.handleNotFound(w, r)
		return
	}
	switch {
	case rest == "events":
		s.handleConsultEvents(w, r, id)
	case r.Method == http.MethodDelete:
		if err := s.consult.Delete(id); errors.Is(err, archive.ErrSessionNotFound) {
			writeError(w, http.StatusNotFound, err.Error())
			return
		} else if err != nil {
			s.internalError(w, "delete archive consult failed", err)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	default:
		methodNotAllowed(w, http.MethodDelete)
	}
}

// handleConsultEvents answers like GET /api/events but over the archived data
// of one consult session; the response and the X-Archived-Data header say so.
func (s *server) handleConsultEvents(w http.ResponseWriter, r *http.Request, id string) {
	if !requireGET(w, r) {
		return
	}
	f, msg := parseEventFilter(r.URL.Query())
	if msg != "" {
		writeError(w, http.StatusBadRequest, msg)
		return
	}
	var out eventsResponse
	err := s.consult.Use(id, func(st *store.Store) error {
		if f.Grouped {
			page, qerr := st.QueryEventGroupsPage(r.Context(), f)
			if qerr != nil {
				return qerr
			}
			out = newGroupedEventsResponse(page.Groups, page.Total, page.ScanCapped, f)
			return nil
		}
		evs, total, qerr := st.QueryEvents(r.Context(), f)
		if qerr != nil {
			return qerr
		}
		out = newEventsResponse(evs, total, f)
		return nil
	})
	if errors.Is(err, archive.ErrSessionNotFound) {
		writeError(w, http.StatusNotFound, err.Error())
		return
	}
	if err != nil {
		s.internalError(w, "query archive consult events failed", err)
		return
	}
	w.Header().Set("X-Archived-Data", "true")
	writeJSON(w, http.StatusOK, consultEventsResponse{eventsResponse: out, Archived: true, Session: id})
}
