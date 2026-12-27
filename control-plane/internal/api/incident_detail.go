package api

import (
	"context"
	"encoding/csv"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	// maxIncidentCSVRows caps one related-events export, which is also its
	// default size.
	maxIncidentCSVRows = 10000
	incidentFormatCSV  = "csv"
)

// incidentRuleSnapshot is the rule as it is now, shown beside its incident.
type incidentRuleSnapshot struct {
	Name           string          `json:"name"`
	Filter         alarmFilterJSON `json:"filter"`
	GroupBy        []string        `json:"group_by"`
	Threshold      int             `json:"threshold"`
	WindowSeconds  int             `json:"window_seconds"`
	SilenceMinutes int             `json:"silence_minutes"`
	NotifyChannel  string          `json:"notify_channel"`
	ruleConditionsJSON
}

type incidentRangeResponse struct {
	From string `json:"from"`
	To   string `json:"to"`
}

// maxIncidentNoteChars bounds one incident note, in characters.
const maxIncidentNoteChars = 2000

// Activity event types of an incident.
const (
	activityOpened       = "opened"
	activityAcknowledged = "acknowledged"
	activityResolved     = "resolved"
)

// incidentActivityResponse is one event of an incident's history; By is null
// when the actor was not recorded.
type incidentActivityResponse struct {
	Type string  `json:"type"`
	By   *string `json:"by"`
	At   string  `json:"at"`
}

type incidentNoteResponse struct {
	ID        string `json:"id"`
	Author    string `json:"author"`
	Text      string `json:"text"`
	CreatedAt string `json:"created_at"`
}

func toIncidentNoteResponse(n store.IncidentNote) incidentNoteResponse {
	return incidentNoteResponse{ID: n.ID, Author: n.Author, Text: n.Text, CreatedAt: formatTime(n.CreatedAt)}
}

// incidentActivity lists what happened to an incident, oldest first.
func incidentActivity(inc store.Incident) []incidentActivityResponse {
	system := store.IncidentActorSystem
	out := []incidentActivityResponse{{Type: activityOpened, By: &system, At: formatTime(inc.OpenedAt)}}
	if inc.AcknowledgedAt != nil {
		out = append(out, incidentActivityResponse{Type: activityAcknowledged, By: inc.AcknowledgedBy, At: formatTime(*inc.AcknowledgedAt)})
	}
	resolvedAt := inc.ResolvedAt
	if resolvedAt == nil {
		resolvedAt = inc.ClosedAt // resolved before attribution existed
	}
	if resolvedAt != nil {
		out = append(out, incidentActivityResponse{Type: activityResolved, By: inc.ResolvedBy, At: formatTime(*resolvedAt)})
	}
	return out
}

// incidentDetailResponse is GET /api/incidents/{id}.
type incidentDetailResponse struct {
	incidentResponse
	Rule               incidentRuleSnapshot       `json:"rule"`
	Group              map[string]string          `json:"group"`
	Range              incidentRangeResponse      `json:"range"`
	NotifiedAt         *string                    `json:"notified_at"`
	Activity           []incidentActivityResponse `json:"activity"`
	Notes              []incidentNoteResponse     `json:"notes"`
	DistinctStatements int                        `json:"distinct_statements"`
	Changes            []incidentChangeResponse   `json:"changes"`
}

type valueCountResponse struct {
	Value string `json:"value"`
	Count int    `json:"count"`
}

type incidentTopsResponse struct {
	Actions     []valueCountResponse `json:"actions"`
	Objects     []valueCountResponse `json:"objects"`
	Databases   []valueCountResponse `json:"databases"`
	ClientHosts []valueCountResponse `json:"client_hosts"`
	Principals  []valueCountResponse `json:"principals"`
}

type seriesPointResponse struct {
	At    string `json:"at"`
	Count int    `json:"count"`
}

type incidentSeriesResponse struct {
	BucketSeconds int                   `json:"bucket_seconds"`
	Threshold     int                   `json:"threshold"`
	Points        []seriesPointResponse `json:"points"`
}

// incidentBreakdownResponse is GET /api/incidents/{id}/breakdown.
type incidentBreakdownResponse struct {
	Range              incidentRangeResponse  `json:"range"`
	Total              int                    `json:"total"`
	DistinctStatements int                    `json:"distinct_statements"`
	Tops               incidentTopsResponse   `json:"tops"`
	Series             incidentSeriesResponse `json:"series"`
}

// incidentScope loads the incident, its rule and the evaluated range. It
// writes the error response itself and reports whether the scope is usable.
func (s *server) incidentScope(ctx context.Context, w http.ResponseWriter, id string) (store.Incident, store.IncidentScope, bool) {
	inc, err := s.store.GetIncident(ctx, id)
	if err != nil {
		s.alarmErr(w, err, "incident not found", "get incident failed", "incident_id", id)
		return store.Incident{}, store.IncidentScope{}, false
	}
	rule, err := s.store.GetRule(ctx, inc.RuleID)
	if err != nil {
		s.alarmErr(w, err, "incident not found", "get incident rule failed", "incident_id", id)
		return store.Incident{}, store.IncidentScope{}, false
	}
	if !s.setRuleZone(ctx, w, &rule) {
		return store.Incident{}, store.IncidentScope{}, false
	}
	from, to := store.IncidentRange(inc, rule, s.now())
	return inc, store.IncidentScope{
		Rule: rule, Rules: rules.UnreadableForms(rule), IncidentID: inc.ID,
		GroupKey: inc.GroupKey, From: from, To: to,
	}, true
}

// handleIncidentDetail serves GET /api/incidents/{id}.
func (s *server) handleIncidentDetail(w http.ResponseWriter, r *http.Request, id string) {
	inc, sc, ok := s.incidentScope(r.Context(), w, id)
	if !ok {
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
	distinct, err := s.store.IncidentDistinctStatements(r.Context(), sc)
	if err != nil {
		s.internalError(w, "count incident statements failed", err, "incident_id", id)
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
	writeJSON(w, http.StatusOK, incidentDetailResponse{
		incidentResponse: toIncidentResponse(inc, sc.Rule.Name),
		Rule: incidentRuleSnapshot{
			Name: sc.Rule.Name, Filter: sc.Rule.Filter, GroupBy: groupBy, Threshold: sc.Rule.Threshold,
			WindowSeconds: sc.Rule.WindowSeconds, SilenceMinutes: sc.Rule.SilenceMinutes, NotifyChannel: sc.Rule.NotifyChannel,
			ruleConditionsJSON: toRuleConditions(sc.Rule),
		},
		Group:      group,
		Range:      incidentRangeResponse{From: formatTime(sc.From), To: formatTime(sc.To)},
		NotifiedAt: notifiedAt(inc),
		Activity:   incidentActivity(inc),
		Notes:      noteOut,

		DistinctStatements: distinct,
		Changes:            changeOut,
	})
}

// handleAddIncidentNote serves POST /api/incidents/{id}/notes.
func (s *server) handleAddIncidentNote(w http.ResponseWriter, r *http.Request, id string) {
	var req struct {
		Text string `json:"text"`
	}
	if !decodeJSONBody(w, r, &req) {
		return
	}
	text := strings.TrimSpace(req.Text)
	if n := utf8.RuneCountInString(text); n < 1 || n > maxIncidentNoteChars {
		writeError(w, http.StatusBadRequest, "text must be 1 to "+strconv.Itoa(maxIncidentNoteChars)+" characters")
		return
	}
	note, err := s.store.AddIncidentNote(r.Context(), id, actorName(r), text, s.now())
	if err != nil {
		s.alarmErr(w, err, "incident not found", "add incident note failed", "incident_id", id)
		return
	}
	s.publishIncidentState(r.Context(), "incident.updated", id)
	writeJSON(w, http.StatusCreated, toIncidentNoteResponse(note))
}

func notifiedAt(inc store.Incident) *string {
	if inc.NotifiedAt == nil {
		return nil
	}
	return formatTimePtr(*inc.NotifiedAt)
}

// handleIncidentEvents serves GET /api/incidents/{id}/events with limit,
// offset and format=csv. The JSON page has the /api/events shape.
func (s *server) handleIncidentEvents(w http.ResponseWriter, r *http.Request, id string) {
	q := r.URL.Query()
	asCSV := false
	switch q.Get("format") {
	case "", "json":
	case incidentFormatCSV:
		asCSV = true
	default:
		writeError(w, http.StatusBadRequest, "format must be json or csv")
		return
	}
	limit, maxLimit := store.DefaultEventLimit, store.MaxEventLimit
	if asCSV {
		limit, maxLimit = maxIncidentCSVRows, maxIncidentCSVRows
	}
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 {
			writeError(w, http.StatusBadRequest, "limit must be a positive integer")
			return
		}
		limit = min(n, maxLimit)
	}
	offset := 0
	if v := q.Get("offset"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			writeError(w, http.StatusBadRequest, "offset must be a non-negative integer")
			return
		}
		offset = n
	}
	_, sc, ok := s.incidentScope(r.Context(), w, id)
	if !ok {
		return
	}
	evs, total, err := s.store.IncidentEvents(r.Context(), sc, limit, offset)
	if err != nil {
		s.internalError(w, "query incident events failed", err, "incident_id", id)
		return
	}
	if asCSV {
		writeEventsCSV(w, id, evs)
		return
	}
	split, err := s.store.SplitPartIDs(r.Context(), evs)
	if err != nil {
		s.internalError(w, "mark incident split statements failed", err, "incident_id", id)
		return
	}
	out := make([]eventResponse, 0, len(evs))
	for _, e := range evs {
		resp := toEventResponse(e)
		resp.SplitPart = split[e.ID]
		out = append(out, resp)
	}
	if err := s.annotateQueryResults(r.Context(), evs, out); err != nil {
		s.internalError(w, "annotate incident query results failed", err, "incident_id", id)
		return
	}
	writeJSON(w, http.StatusOK, eventsResponse{Items: out, Total: total, Limit: limit, Offset: offset})
}

var incidentCSVHeader = []string{"id", "occurred_at", "instance_id", "database_name", "category", "action",
	"principal", "client_host", "object_name", "success", "severity", "application_name", "statement"}

// csvText neutralizes cells a spreadsheet would run as a formula.
func csvText(v string) string {
	if v != "" && strings.ContainsRune("=+-@\t\r", rune(v[0])) {
		return "'" + v
	}
	return v
}

func csvOpt(v *string) string {
	if v == nil {
		return ""
	}
	return csvText(*v)
}

func writeEventsCSV(w http.ResponseWriter, incidentID string, evs []store.Event) {
	w.Header().Set("Content-Type", "text/csv; charset=utf-8")
	w.Header().Set("Content-Disposition", `attachment; filename="incident-`+incidentID+`-events.csv"`)
	noStore(w)
	w.WriteHeader(http.StatusOK)
	cw := csv.NewWriter(w)
	_ = cw.Write(incidentCSVHeader)
	for _, e := range evs {
		_ = cw.Write([]string{e.ID, formatTime(e.OccurredAt), csvText(e.InstanceID), csvOpt(e.DatabaseName),
			e.Category, csvText(e.Action), csvText(e.Principal), csvOpt(e.ClientHost), csvOpt(e.ObjectName),
			strconv.FormatBool(e.Success), e.Severity, csvOpt(e.ApplicationName), csvOpt(e.Statement)})
	}
	cw.Flush()
}

func toValueCounts(in []store.ValueCount) []valueCountResponse {
	out := make([]valueCountResponse, 0, len(in))
	for _, v := range in {
		out = append(out, valueCountResponse{Value: v.Value, Count: v.Count})
	}
	return out
}

// handleIncidentBreakdown serves GET /api/incidents/{id}/breakdown.
func (s *server) handleIncidentBreakdown(w http.ResponseWriter, r *http.Request, id string) {
	_, sc, ok := s.incidentScope(r.Context(), w, id)
	if !ok {
		return
	}
	b, err := s.store.IncidentBreakdown(r.Context(), sc)
	if err != nil {
		s.internalError(w, "incident breakdown failed", err, "incident_id", id)
		return
	}
	points := make([]seriesPointResponse, len(b.SeriesCounts))
	for i, c := range b.SeriesCounts {
		points[i] = seriesPointResponse{At: formatTime(b.SeriesStart.Add(time.Duration(i) * b.Bucket)), Count: c}
	}
	writeJSON(w, http.StatusOK, incidentBreakdownResponse{
		Range:              incidentRangeResponse{From: formatTime(sc.From), To: formatTime(sc.To)},
		Total:              b.Total,
		DistinctStatements: b.DistinctStatements,
		Tops: incidentTopsResponse{
			Actions: toValueCounts(b.Actions), Objects: toValueCounts(b.Objects), Databases: toValueCounts(b.Databases),
			ClientHosts: toValueCounts(b.ClientHosts), Principals: toValueCounts(b.Principals),
		},
		Series: incidentSeriesResponse{BucketSeconds: int(b.Bucket / time.Second), Threshold: sc.Rule.Threshold, Points: points},
	})
}
