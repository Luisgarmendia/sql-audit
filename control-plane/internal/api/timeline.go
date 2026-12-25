package api

import (
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

type timelineResponse struct {
	Items     []eventResponse `json:"items"`
	Total     int             `json:"total"`
	Truncated bool            `json:"truncated"`
}

// handleTimeline serves GET /api/timeline: events for one principal or client
// host across instances in chronological order.
func (s *server) handleTimeline(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	principal, clientHost := q.Get("principal"), q.Get("client_host")
	if strings.TrimSpace(principal) == "" && strings.TrimSpace(clientHost) == "" {
		writeError(w, http.StatusBadRequest, "principal or client_host is required")
		return
	}
	f := store.EventFilter{
		InstanceID: q.Get("instance"),
		Principal:  principal,
		ClientHost: clientHost,
	}
	if v := q.Get("from"); v != "" {
		t, err := time.Parse(time.RFC3339, v)
		if err != nil {
			writeError(w, http.StatusBadRequest, "from must be RFC3339")
			return
		}
		f.From = t
	}
	if v := q.Get("to"); v != "" {
		t, err := time.Parse(time.RFC3339, v)
		if err != nil {
			writeError(w, http.StatusBadRequest, "to must be RFC3339")
			return
		}
		f.To = t
	}
	rng := q.Get("range")
	if rng != "" && !store.ValidDashboardRange(rng) {
		writeError(w, http.StatusBadRequest, "range must be 1h, 24h, 7d, 30d or all")
		return
	}
	if f.From.IsZero() && f.To.IsZero() {
		if rng == "" {
			rng = store.DashboardRange24h
		}
		from, to, err := store.TimelineRange(rng, time.Now())
		if err != nil {
			writeError(w, http.StatusBadRequest, "range must be 1h, 24h, 7d, 30d or all")
			return
		}
		f.From, f.To = from, to
	}
	limit, offset := store.DefaultTimelineLimit, 0
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 {
			writeError(w, http.StatusBadRequest, "limit must be a positive integer")
			return
		}
		if n > store.MaxTimelineLimit {
			n = store.MaxTimelineLimit
		}
		limit = n
	}
	if v := q.Get("offset"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			writeError(w, http.StatusBadRequest, "offset must be a non-negative integer")
			return
		}
		offset = n
	}
	evs, total, err := s.store.Timeline(r.Context(), f, limit, offset)
	if err != nil {
		s.log.Error("timeline query failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	split, err := s.store.SplitPartIDs(r.Context(), evs)
	if err != nil {
		s.log.Error("mark split statement parts failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	items := make([]eventResponse, 0, len(evs))
	for _, e := range evs {
		item := toEventResponse(e)
		item.SplitPart = split[e.ID]
		items = append(items, item)
	}
	if err := s.annotateQueryResults(r.Context(), evs, items); err != nil {
		s.log.Error("annotate query results failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, timelineResponse{
		Items: items, Total: total, Truncated: offset+len(items) < total,
	})
}
