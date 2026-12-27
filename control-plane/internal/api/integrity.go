package api

import (
	"context"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/integrity"
	"github.com/sqlaudit/control-plane/internal/store"
)

// IntegrityStore is the reconciliation and integrity seal persistence the API
// needs.
type IntegrityStore interface {
	ListAgentFileCounts(ctx context.Context, instanceID string) ([]store.FileCount, error)
	GetInstanceAgentStartedAt(ctx context.Context, instanceID string) (time.Time, bool, error)
	CountStoredEventsByFile(ctx context.Context, instanceID string, since time.Time, fileNames []string) (map[string]int64, error)
	ListIntegrityInstances(ctx context.Context) ([]string, error)
	LatestIntegritySeal(ctx context.Context, instanceID string) (*store.IntegritySeal, error)
	MissingIntegrityHours(ctx context.Context, instanceID string, from, to time.Time, limit int) ([]time.Time, error)
	EventsForPeriod(ctx context.Context, instanceID string, start, end time.Time) ([]store.Event, error)
	InsertIntegritySeal(ctx context.Context, seal store.IntegritySeal) (bool, error)
	ListIntegritySeals(ctx context.Context, instanceID string, from, to *time.Time) ([]store.IntegritySeal, error)
}

type reconciliationRow struct {
	FileName   string `json:"file_name"`
	Delivered  int64  `json:"delivered"`
	Stored     int64  `json:"stored"`
	Difference int64  `json:"difference"`
}

type reconciliationSummary struct {
	Files     int   `json:"files"`
	Delivered int64 `json:"delivered"`
	Stored    int64 `json:"stored"`
	OK        bool  `json:"ok"`
}

type reconciliationResponse struct {
	InstanceID string                `json:"instance_id"`
	StartedAt  *string               `json:"started_at"`
	Rows       []reconciliationRow   `json:"rows"`
	Summary    reconciliationSummary `json:"summary"`
}

// handleIntegrityReconciliation serves GET /api/integrity/reconciliation
// (viewer): per file reported by the agent, delivered vs stored events since
// the agent started.
func (s *server) handleIntegrityReconciliation(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	instanceID := strings.TrimSpace(r.URL.Query().Get("instance_id"))
	if instanceID == "" {
		writeError(w, http.StatusBadRequest, "instance_id is required")
		return
	}
	counts, err := s.store.ListAgentFileCounts(r.Context(), instanceID)
	if err != nil {
		s.internalError(w, "list agent file counts failed", err, "instance_id", instanceID)
		return
	}
	startedAt, hasStart, err := s.store.GetInstanceAgentStartedAt(r.Context(), instanceID)
	if err != nil {
		s.internalError(w, "read agent start failed", err, "instance_id", instanceID)
		return
	}
	since := time.Time{}
	var started *string
	if hasStart {
		since = startedAt
		started = formatTimePtr(startedAt)
	}
	names := make([]string, 0, len(counts))
	for _, c := range counts {
		names = append(names, c.FileName)
	}
	stored, err := s.store.CountStoredEventsByFile(r.Context(), instanceID, since, names)
	if err != nil {
		s.internalError(w, "count stored events by file failed", err, "instance_id", instanceID)
		return
	}
	out := reconciliationResponse{
		InstanceID: instanceID, StartedAt: started,
		Rows: make([]reconciliationRow, 0, len(counts)),
	}
	ok := true
	for _, c := range counts {
		st := stored[c.FileName]
		diff := st - c.RowsDelivered
		if diff != 0 {
			ok = false
		}
		out.Rows = append(out.Rows, reconciliationRow{
			FileName: c.FileName, Delivered: c.RowsDelivered, Stored: st, Difference: diff,
		})
		out.Summary.Delivered += c.RowsDelivered
		out.Summary.Stored += st
	}
	out.Summary.Files = len(out.Rows)
	out.Summary.OK = ok
	writeJSON(w, http.StatusOK, out)
}

type sealResponse struct {
	ID          int64  `json:"id"`
	InstanceID  string `json:"instance_id"`
	PeriodStart string `json:"period_start"`
	PeriodEnd   string `json:"period_end"`
	EventCount  int64  `json:"event_count"`
	PrevHash    string `json:"prev_hash"`
	Hash        string `json:"hash"`
	CreatedAt   string `json:"created_at"`
}

func toSealResponse(s store.IntegritySeal) sealResponse {
	return sealResponse{
		ID: s.ID, InstanceID: s.InstanceID, PeriodStart: formatTime(s.PeriodStart),
		PeriodEnd: formatTime(s.PeriodEnd), EventCount: s.EventCount,
		PrevHash: s.PrevHash, Hash: s.Hash, CreatedAt: formatTime(s.CreatedAt),
	}
}

func parseOptionalTimeQuery(q string) (time.Time, bool, string) {
	if strings.TrimSpace(q) == "" {
		return time.Time{}, false, ""
	}
	t, err := time.Parse(time.RFC3339, q)
	if err != nil {
		return time.Time{}, false, err.Error()
	}
	return t.UTC(), true, ""
}

// handleIntegritySeals serves GET /api/integrity/seals (viewer), listing seals
// and exporting them as JSON.
func (s *server) handleIntegritySeals(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	format := strings.TrimSpace(q.Get("format"))
	if format == "" {
		format = "json"
	}
	if format != "json" {
		writeError(w, http.StatusBadRequest, "format must be json")
		return
	}
	var fromPtr, toPtr *time.Time
	if t, ok, msg := parseOptionalTimeQuery(q.Get("from")); msg != "" {
		writeError(w, http.StatusBadRequest, "from must be RFC3339")
		return
	} else if ok {
		fromPtr = &t
	}
	if t, ok, msg := parseOptionalTimeQuery(q.Get("to")); msg != "" {
		writeError(w, http.StatusBadRequest, "to must be RFC3339")
		return
	} else if ok {
		toPtr = &t
	}
	instanceID := strings.TrimSpace(q.Get("instance_id"))
	seals, err := s.store.ListIntegritySeals(r.Context(), instanceID, fromPtr, toPtr)
	if err != nil {
		s.internalError(w, "list integrity seals failed", err, "instance_id", instanceID)
		return
	}
	out := make([]sealResponse, 0, len(seals))
	for _, s := range seals {
		out = append(out, toSealResponse(s))
	}
	if strings.TrimSpace(q.Get("format")) == "json" {
		name := "integrity-seals.json"
		if instanceID != "" {
			name = "integrity-seals-" + instanceID + ".json"
		}
		w.Header().Set("Content-Disposition", `attachment; filename="`+name+`"`)
	}
	writeJSON(w, http.StatusOK, out)
}

// handleIntegritySeal serves POST /api/integrity/seal (admin), sealing missing
// closed UTC hours up to the last closed hour or the given closed range.
func (s *server) handleIntegritySeal(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	var req struct {
		InstanceID string `json:"instance_id"`
		From       string `json:"from"`
		To         string `json:"to"`
	}
	if !decodeJSONBody(w, r, &req) {
		return
	}
	now := s.now().UTC()
	currentHour := now.Truncate(time.Hour)
	var from, to time.Time
	if t, ok, msg := parseOptionalTimeQuery(req.From); msg != "" {
		writeError(w, http.StatusBadRequest, "from must be RFC3339")
		return
	} else if ok {
		from = t
	}
	if t, ok, msg := parseOptionalTimeQuery(req.To); msg != "" {
		writeError(w, http.StatusBadRequest, "to must be RFC3339")
		return
	} else if ok {
		to = t
	}
	if to.IsZero() {
		to = currentHour
	}
	if !to.Equal(to.Truncate(time.Hour)) || to.After(currentHour) {
		writeError(w, http.StatusBadRequest, "to must be a closed UTC hour not in the current hour")
		return
	}
	if !from.IsZero() && (!from.Equal(from.Truncate(time.Hour)) || !from.Before(to)) {
		writeError(w, http.StatusBadRequest, "from must be an exact UTC hour before to")
		return
	}
	id := strings.TrimSpace(req.InstanceID)
	sealFailed := func(instanceID string, cause error) {
		data := map[string]any{"error": cause.Error()}
		if instanceID != "" {
			data["instance_id"] = instanceID
		}
		s.publish("integrity.seal_failed", data)
	}
	created := 0
	if id != "" {
		n, err := integrity.SealRange(r.Context(), s.store, id, from, to, now, 0)
		if err != nil {
			sealFailed(id, err)
			s.internalError(w, "seal integrity hours failed", err, "instance_id", id)
			return
		}
		created = n
	} else {
		ids, err := s.store.ListIntegrityInstances(r.Context())
		if err != nil {
			sealFailed("", err)
			s.internalError(w, "list instances with events failed", err)
			return
		}
		for _, inst := range ids {
			n, err := integrity.SealRange(r.Context(), s.store, inst, from, to, now, 0)
			if err != nil {
				sealFailed(inst, err)
				s.internalError(w, "seal integrity hours failed", err, "instance_id", inst)
				return
			}
			created += n
		}
	}
	if created > 0 {
		data := map[string]any{"count": created}
		if id != "" {
			data["instance_id"] = id
		}
		s.publish("integrity.seal_created", data)
	}
	writeJSON(w, http.StatusOK, map[string]int{"created": created})
}

type integrityMismatchResponse struct {
	PeriodStart string `json:"period_start"`
	PeriodEnd   string `json:"period_end"`
	Reason      string `json:"reason"`
}

type integrityVerifyResponse struct {
	Valid      bool                        `json:"valid"`
	Checked    int                         `json:"checked"`
	Mismatches []integrityMismatchResponse `json:"mismatches"`
}

// handleIntegrityVerify serves GET /api/integrity/verify (viewer): recomputes
// the seals in range from the currently stored events and compares them.
func (s *server) handleIntegrityVerify(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	instanceID := strings.TrimSpace(q.Get("instance_id"))
	if instanceID == "" {
		writeError(w, http.StatusBadRequest, "instance_id is required")
		return
	}
	var fromPtr, toPtr *time.Time
	if t, ok, msg := parseOptionalTimeQuery(q.Get("from")); msg != "" {
		writeError(w, http.StatusBadRequest, "from must be RFC3339")
		return
	} else if ok {
		fromPtr = &t
	}
	if t, ok, msg := parseOptionalTimeQuery(q.Get("to")); msg != "" {
		writeError(w, http.StatusBadRequest, "to must be RFC3339")
		return
	} else if ok {
		toPtr = &t
	}
	res, err := integrity.Verify(r.Context(), s.store, instanceID, fromPtr, toPtr)
	if err != nil {
		s.internalError(w, "verify integrity seals failed", err, "instance_id", instanceID)
		return
	}
	out := integrityVerifyResponse{
		Valid: res.Valid, Checked: res.Checked,
		Mismatches: make([]integrityMismatchResponse, 0, len(res.Mismatches)),
	}
	for _, m := range res.Mismatches {
		out.Mismatches = append(out.Mismatches, integrityMismatchResponse{
			PeriodStart: formatTime(m.PeriodStart), PeriodEnd: formatTime(m.PeriodEnd), Reason: m.Reason,
		})
	}
	writeJSON(w, http.StatusOK, out)
}
