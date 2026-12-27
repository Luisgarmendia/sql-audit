package api

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"sort"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/store"
)

// maxEvidenceRows caps one evidence package; over-limit requests are rejected
// before the events are loaded.
const maxEvidenceRows = 10000

// EvidenceStore is the event query persistence the evidence endpoint needs.
type EvidenceStore interface {
	QueryEventsForEvidenceBounded(ctx context.Context, f store.EventFilter, maxRows int) ([]store.Event, error)
	IncidentEvidenceEventsBounded(ctx context.Context, sc store.IncidentScope, maxRows int) ([]store.Event, error)
}

// configIncidentChangesStore is the language-aware config change query the
// concrete store provides.
type configIncidentChangesStore interface {
	ConfigIncidentChangesLang(ctx context.Context, lang i18n.Lang, r store.AlarmRule, inc store.Incident, now time.Time) ([]store.BaselineChange, error)
}

// configIncidentChanges derives a config incident's changes in the request
// language when the store supports it.
func (s *server) configIncidentChanges(ctx context.Context, req *http.Request, rule store.AlarmRule, inc store.Incident) ([]store.BaselineChange, error) {
	if ls, ok := s.store.(configIncidentChangesStore); ok {
		return ls.ConfigIncidentChangesLang(ctx, s.languageFor(req), rule, inc, s.now())
	}
	return s.store.ConfigIncidentChanges(ctx, rule, inc, s.now())
}

type evidenceIncidentDocument struct {
	incidentResponse
	Rule               incidentRuleSnapshot       `json:"rule"`
	Group              map[string]string          `json:"group"`
	Range              incidentRangeResponse      `json:"range"`
	NotifiedAt         *string                    `json:"notified_at"`
	Activity           []incidentActivityResponse `json:"activity"`
	Notes              []incidentNoteResponse     `json:"notes"`
	EventIDs           []string                   `json:"event_ids"`
	DistinctStatements int                        `json:"distinct_statements"`
	Changes            []incidentChangeResponse   `json:"changes"`
}

var evidenceParams = map[string]bool{
	"incident_id": true, "from": true, "to": true, "instance_id": true, "instance": true,
	"principal": true, "client_host": true, "category": true, "action": true,
	"object": true, "database": true, "include_batches": true,
}

// handleEvidence serves GET /api/evidence: a signed, self-verifying ZIP
// package for one incident or for a range of stored events.
func (s *server) handleEvidence(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	for k := range q {
		if !evidenceParams[k] {
			writeError(w, http.StatusBadRequest, "unknown parameter: "+k)
			return
		}
	}
	incidentID := strings.TrimSpace(q.Get("incident_id"))
	if incidentID != "" {
		for k := range q {
			if k != "incident_id" {
				writeError(w, http.StatusBadRequest, "incident_id cannot be combined with range filters")
				return
			}
		}
		s.evidenceIncident(w, r, incidentID)
		return
	}
	s.evidenceRange(w, r)
}

func (s *server) evidenceIncident(w http.ResponseWriter, r *http.Request, id string) {
	inc, sc, ok := s.incidentScope(r.Context(), w, id)
	if !ok {
		return
	}
	if sc.To.Sub(sc.From) > reports.MaxRangeDays*24*time.Hour {
		writeError(w, http.StatusUnprocessableEntity, fmt.Sprintf("range must be at most %d days", reports.MaxRangeDays))
		return
	}
	key := s.archiveKey(w)
	if key == nil {
		return
	}
	events, err := s.store.IncidentEvidenceEventsBounded(r.Context(), sc, maxEvidenceRows)
	if err != nil {
		if errors.Is(err, store.ErrEvidenceTooManyEvents) {
			writeError(w, http.StatusRequestEntityTooLarge, fmt.Sprintf("evidence exceeds maximum row count of %d", maxEvidenceRows))
			return
		}
		s.internalError(w, "query incident evidence events failed", err, "incident_id", id)
		return
	}
	distinct, err := s.store.IncidentDistinctStatements(r.Context(), sc)
	if err != nil {
		s.internalError(w, "count incident statements failed", err, "incident_id", id)
		return
	}
	group, err := store.ParseGroupKey(inc.GroupKey)
	if err != nil {
		s.internalError(w, "parse incident group failed", err, "incident_id", id)
		return
	}
	groupBy := sc.Rule.GroupBy
	if groupBy == nil {
		groupBy = []string{}
	}
	notes, err := s.store.ListIncidentNotes(r.Context(), id)
	if err != nil {
		s.internalError(w, "list incident notes failed", err, "incident_id", id)
		return
	}
	noteOut := make([]incidentNoteResponse, 0, len(notes))
	for _, n := range notes {
		noteOut = append(noteOut, toIncidentNoteResponse(n))
	}
	changes, err := s.store.BaselineIncidentChanges(r.Context(), id)
	if err != nil {
		s.internalError(w, "list incident changes failed", err, "incident_id", id)
		return
	}
	if sc.Rule.TemplateID == "config" {
		configChanges, err := s.configIncidentChanges(r.Context(), r, sc.Rule, inc)
		if err != nil {
			s.internalError(w, "derive config incident changes failed", err, "incident_id", id)
			return
		}
		changes = append(changes, configChanges...)
		sort.SliceStable(changes, func(i, j int) bool {
			if !changes[i].DetectedAt.Equal(changes[j].DetectedAt) {
				return changes[i].DetectedAt.Before(changes[j].DetectedAt)
			}
			return changes[i].ID < changes[j].ID
		})
	}
	changeOut := make([]incidentChangeResponse, 0, len(changes))
	for _, c := range changes {
		changeOut = append(changeOut, toIncidentChangeResponse(c))
	}
	eventIDs := make([]string, 0, len(events))
	for _, e := range events {
		eventIDs = append(eventIDs, e.ID)
	}
	doc := evidenceIncidentDocument{
		incidentResponse: toIncidentResponse(inc, sc.Rule.Name),
		Rule: incidentRuleSnapshot{
			Name: sc.Rule.Name, Filter: sc.Rule.Filter, GroupBy: groupBy, Threshold: sc.Rule.Threshold,
			WindowSeconds: sc.Rule.WindowSeconds, SilenceMinutes: sc.Rule.SilenceMinutes,
			NotifyChannel: sc.Rule.NotifyChannel, ruleConditionsJSON: toRuleConditions(sc.Rule),
		},
		Group:              group,
		Range:              incidentRangeResponse{From: formatTime(sc.From), To: formatTime(sc.To)},
		NotifiedAt:         notifiedAt(inc),
		Activity:           incidentActivity(inc),
		Notes:              noteOut,
		EventIDs:           eventIDs,
		DistinctStatements: distinct,
		Changes:            changeOut,
	}
	incidentJSON, err := json.MarshalIndent(doc, "", "  ")
	if err != nil {
		s.internalError(w, "encode incident.json failed", err, "incident_id", id)
		return
	}
	pkg, _, err := archive.BuildEvidence(archive.EvidenceParams{
		Key: key, Version: s.version, Now: s.now(), Kind: "incident", IncidentID: id,
		IncidentJSON: incidentJSON, Events: events,
	})
	if err != nil {
		s.internalError(w, "build evidence package failed", err, "incident_id", id)
		return
	}
	writeEvidenceZip(w, pkg, "evidence-incident-"+safeEvidenceName(id)+".zip")
}

func safeEvidenceName(v string) string {
	var b strings.Builder
	for _, r := range v {
		if r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' || r >= '0' && r <= '9' || r == '-' || r == '_' {
			b.WriteRune(r)
		} else {
			b.WriteByte('_')
		}
	}
	if b.Len() == 0 {
		return "x"
	}
	return b.String()
}

func (s *server) evidenceRange(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	fromRaw, toRaw := strings.TrimSpace(q.Get("from")), strings.TrimSpace(q.Get("to"))
	if fromRaw == "" || toRaw == "" {
		writeError(w, http.StatusBadRequest, "incident_id or from and to are required")
		return
	}
	from, err := time.Parse(time.RFC3339, fromRaw)
	if err != nil {
		writeError(w, http.StatusBadRequest, "from must be RFC3339")
		return
	}
	to, err := time.Parse(time.RFC3339, toRaw)
	if err != nil {
		writeError(w, http.StatusBadRequest, "to must be RFC3339")
		return
	}
	if !to.After(from) {
		writeError(w, http.StatusBadRequest, "to must be after from")
		return
	}
	if to.Sub(from) > reports.MaxRangeDays*24*time.Hour {
		writeError(w, http.StatusUnprocessableEntity, fmt.Sprintf("range must be at most %d days", reports.MaxRangeDays))
		return
	}
	f := store.EventFilter{
		From: from.UTC(), To: to.UTC(),
		InstanceID: strings.TrimSpace(q.Get("instance_id")),
		Principal:  q.Get("principal"), ClientHost: q.Get("client_host"),
		Category: strings.TrimSpace(q.Get("category")), Action: q.Get("action"),
		Object: q.Get("object"), DatabaseName: q.Get("database"),
	}
	if f.InstanceID == "" {
		f.InstanceID = strings.TrimSpace(q.Get("instance"))
	}
	if f.Category != "" && !validCategories[f.Category] {
		writeError(w, http.StatusBadRequest, "unknown category")
		return
	}
	switch q.Get("include_batches") {
	case "", "0":
	case "1":
		f.IncludeBatches = true
	default:
		writeError(w, http.StatusBadRequest, "include_batches must be 0 or 1")
		return
	}
	key := s.archiveKey(w)
	if key == nil {
		return
	}
	events, err := s.store.QueryEventsForEvidenceBounded(r.Context(), f, maxEvidenceRows)
	if err != nil {
		if errors.Is(err, store.ErrEvidenceTooManyEvents) {
			writeError(w, http.StatusRequestEntityTooLarge, fmt.Sprintf("evidence exceeds maximum row count of %d", maxEvidenceRows))
			return
		}
		s.internalError(w, "query evidence events failed", err)
		return
	}
	filters := map[string]string{
		"from": formatTime(from), "to": formatTime(to),
		"instance_id": f.InstanceID, "principal": f.Principal, "client_host": f.ClientHost,
		"category": f.Category, "action": f.Action, "object": f.Object, "database": f.DatabaseName,
	}
	if f.IncludeBatches {
		filters["include_batches"] = "1"
	}
	pkg, _, err := archive.BuildEvidence(archive.EvidenceParams{
		Key: key, Version: s.version, Now: s.now(), Kind: "range", Filters: filters, Events: events,
	})
	if err != nil {
		s.internalError(w, "build evidence package failed", err)
		return
	}
	name := fmt.Sprintf("evidence-%s-%s.zip", from.UTC().Format("2006-01-02"), to.UTC().Format("2006-01-02"))
	writeEvidenceZip(w, pkg, name)
}

func writeEvidenceZip(w http.ResponseWriter, data []byte, filename string) {
	w.Header().Set("Content-Type", "application/zip")
	w.Header().Set("Content-Disposition", fmt.Sprintf(`attachment; filename="%s"`, filename))
	noStore(w)
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(data)
}
