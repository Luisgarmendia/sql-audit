package api

import (
	"context"
	"errors"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/store"
)

// ReportStore is the report and decision persistence the API needs.
type ReportStore interface {
	ReportPrincipal(ctx context.Context, p store.ReportPrincipalParams) (store.ReportPrincipal, error)
	ReportInstance(ctx context.Context, p store.ReportInstanceParams) (store.ReportInstance, error)
	ReportRisk(ctx context.Context, p store.ReportRiskParams) (store.RiskReport, error)
	CreateReportDecision(ctx context.Context, d store.ReportDecision) (store.ReportDecision, error)
	ListReportDecisions(ctx context.Context, f store.ReportDecisionFilter) ([]store.ReportDecision, int, error)
	DeleteReportDecision(ctx context.Context, id string) error
}

var reportCategoryNames = []string{"login", "ddl", "dml", "permission", "admin"}

type reportRangeResponse struct {
	From         string `json:"from"`
	To           string `json:"to"`
	PreviousFrom string `json:"previous_from"`
	PreviousTo   string `json:"previous_to"`
	Timezone     string `json:"timezone"`

	// The _local fields of the report responses carry the same instant as the
	// field they are named after, with the offset of the report zone.
	FromLocal         string `json:"from_local"`
	ToLocal           string `json:"to_local"`
	PreviousFromLocal string `json:"previous_from_local"`
	PreviousToLocal   string `json:"previous_to_local"`

	// window carries the zone and preset to the export.
	window reports.Window
}

type reportSummaryResponse struct {
	Total            int64            `json:"total"`
	ByCategory       map[string]int64 `json:"by_category"`
	Failed           int64            `json:"failed"`
	SuccessfulLogins int64            `json:"successful_logins"`
	FailedLogins     int64            `json:"failed_logins"`
	DDL              int64            `json:"ddl"`
	Permission       int64            `json:"permission"`
	Admin            int64            `json:"admin"`
	FirstSeen        *string          `json:"first_seen"`
	LastSeen         *string          `json:"last_seen"`
	FirstSeenLocal   *string          `json:"first_seen_local"`
	LastSeenLocal    *string          `json:"last_seen_local"`
}

type reportTopResponse struct {
	Value string `json:"value"`
	Count int64  `json:"count"`
}

type reportSeriesPointResponse struct {
	T          string           `json:"t"`
	End        string           `json:"end"`
	Total      int64            `json:"total"`
	ByCategory map[string]int64 `json:"by_category"`
}

type reportPreviousResponse struct {
	Total      int64               `json:"total"`
	ByCategory map[string]int64    `json:"by_category"`
	Change     map[string]*float64 `json:"change_percent"`
}

type reportTrendsResponse struct {
	Day      []reportSeriesPointResponse `json:"day"`
	Hour     []reportSeriesPointResponse `json:"hour"`
	Previous reportPreviousResponse      `json:"previous"`
}

type reportInstanceRowResponse struct {
	InstanceID     string  `json:"instance_id"`
	Events         int64   `json:"events"`
	Failed         int64   `json:"failed"`
	FirstSeen      *string `json:"first_seen"`
	LastSeen       *string `json:"last_seen"`
	FirstSeenLocal *string `json:"first_seen_local"`
	LastSeenLocal  *string `json:"last_seen_local"`
}

type reportDecisionResponse struct {
	ID        string  `json:"id"`
	Scope     string  `json:"scope"`
	Subject   string  `json:"subject"`
	RangeFrom *string `json:"range_from"`
	RangeTo   *string `json:"range_to"`
	Status    string  `json:"status"`
	Comment   string  `json:"comment"`
	Author    string  `json:"author"`
	CreatedAt string  `json:"created_at"`
	// Omitted in the POST answer, which has no zone.
	RangeFromLocal *string `json:"range_from_local,omitempty"`
	RangeToLocal   *string `json:"range_to_local,omitempty"`
	CreatedAtLocal string  `json:"created_at_local,omitempty"`
}

type reportDecisionsResponse struct {
	Items  []reportDecisionResponse `json:"items"`
	Total  int                      `json:"total"`
	Limit  int                      `json:"limit"`
	Offset int                      `json:"offset"`
}

type reportPrincipalResponse struct {
	Range               reportRangeResponse         `json:"range"`
	Principal           string                      `json:"principal"`
	Instance            string                      `json:"instance,omitempty"`
	Summary             reportSummaryResponse       `json:"summary"`
	TopActions          []reportTopResponse         `json:"top_actions"`
	TopObjects          []reportTopResponse         `json:"top_objects"`
	TopDatabases        []reportTopResponse         `json:"top_databases"`
	TopClientHosts      []reportTopResponse         `json:"top_client_hosts"`
	ByInstance          []reportInstanceRowResponse `json:"by_instance"`
	ByInstanceTotal     int                         `json:"by_instance_total"`
	ByInstanceTruncated bool                        `json:"by_instance_truncated"`
	Trends              reportTrendsResponse        `json:"trends"`
	LatestDecision      *reportDecisionResponse     `json:"latest_decision"`
}

type reportInstanceResponse struct {
	Range               reportRangeResponse     `json:"range"`
	Instance            string                  `json:"instance,omitempty"`
	Summary             reportSummaryResponse   `json:"summary"`
	TopPrincipals       []reportTopResponse     `json:"top_principals"`
	TopObjects          []reportTopResponse     `json:"top_objects"`
	TopFailedPrincipals []reportTopResponse     `json:"top_failed_principals"`
	TopFailedActions    []reportTopResponse     `json:"top_failed_actions"`
	Trends              reportTrendsResponse    `json:"trends"`
	LatestDecision      *reportDecisionResponse `json:"latest_decision"`
}

type riskRowResponse struct {
	EventID    string `json:"event_id"`
	OccurredAt string `json:"occurred_at"`
	InstanceID string `json:"instance_id"`
	Principal  string `json:"principal"`
	ClientHost string `json:"client_host"`
	ObjectName string `json:"object_name"`
	Action     string `json:"action"`
	Reason     string `json:"reason"`

	OccurredAtLocal string `json:"occurred_at_local"`
	// ReasonES is Reason in Spanish, as the PDF prints it.
	ReasonES string `json:"reason_es"`
}

type riskReportResponse struct {
	Preset         string                  `json:"preset"`
	Range          reportRangeResponse     `json:"range"`
	Instance       string                  `json:"instance,omitempty"`
	Rows           []riskRowResponse       `json:"rows"`
	Total          int                     `json:"total"`
	Limit          int                     `json:"limit"`
	LatestDecision *reportDecisionResponse `json:"latest_decision"`
}

func categories(m map[string]int64) map[string]int64 {
	out := make(map[string]int64, len(reportCategoryNames))
	for _, c := range reportCategoryNames {
		out[c] = m[c]
	}
	return out
}

func rangeResponse(w reports.Window) reportRangeResponse {
	return reportRangeResponse{
		From: formatTime(w.Current.From), To: formatTime(w.Current.To),
		PreviousFrom: formatTime(w.Previous.From), PreviousTo: formatTime(w.Previous.To),
		Timezone: w.Zone, window: w,
		FromLocal: localTime(w.Current.From, w.Location), ToLocal: localTime(w.Current.To, w.Location),
		PreviousFromLocal: localTime(w.Previous.From, w.Location), PreviousToLocal: localTime(w.Previous.To, w.Location),
	}
}

// localTime is t in the zone of loc, RFC3339 with its offset.
func localTime(t time.Time, loc *time.Location) string {
	return t.In(loc).Format(time.RFC3339Nano)
}

// localTimePtr is localTime for an optional time: nil without a time or a zone.
func localTimePtr(t time.Time, loc *time.Location) *string {
	if t.IsZero() || loc == nil {
		return nil
	}
	v := localTime(t, loc)
	return &v
}

// reportWindow resolves the period parameters shared by the report endpoints.
// Its parameter errors are reportInputError.
func (s *server) reportWindow(ctx context.Context, q url.Values) (reports.Window, error) {
	_, zone, err := s.requestZone(ctx, q.Get("timezone"))
	if err != nil {
		return reports.Window{}, err
	}
	given := func(name string) bool { return strings.TrimSpace(q.Get(name)) != "" }
	if given("from_day") || given("to_day") {
		if given("range") || given("from") || given("to") {
			return reports.Window{}, reportInput(errors.New("from_day and to_day cannot be combined with range, from or to"))
		}
		w, err := reports.DayWindow(q.Get("from_day"), q.Get("to_day"), zone)
		if err != nil {
			return w, reportInput(err)
		}
		return w, nil
	}
	w, err := reports.ResolveWindow(q.Get("range"), q.Get("from"), q.Get("to"), zone, s.now)
	if err != nil {
		return w, reportInput(err)
	}
	return w, nil
}

func summaryResponse(sm store.ReportSummary, loc *time.Location) reportSummaryResponse {
	return reportSummaryResponse{
		Total: sm.Total, ByCategory: categories(sm.ByCategory), Failed: sm.Failed,
		SuccessfulLogins: sm.SuccessfulLogins, FailedLogins: sm.FailedLogins,
		DDL: sm.DDL, Permission: sm.Permission, Admin: sm.Admin,
		FirstSeen: formatTimePtr(sm.FirstSeen), LastSeen: formatTimePtr(sm.LastSeen),
		FirstSeenLocal: localTimePtr(sm.FirstSeen, loc), LastSeenLocal: localTimePtr(sm.LastSeen, loc),
	}
}

func topResponses(in []store.ReportTop) []reportTopResponse {
	out := make([]reportTopResponse, 0, len(in))
	for _, v := range in {
		out = append(out, reportTopResponse{Value: v.Value, Count: v.Count})
	}
	return out
}

func trendsResponse(tr store.ReportTrends) reportTrendsResponse {
	points := func(in []store.ReportSeriesPoint) []reportSeriesPointResponse {
		out := make([]reportSeriesPointResponse, 0, len(in))
		for _, p := range in {
			// Bucket bounds keep the zone offset, so a repeated hour stays distinct.
			out = append(out, reportSeriesPointResponse{T: p.Start.Format(time.RFC3339), End: p.End.Format(time.RFC3339),
				Total: p.Total, ByCategory: categories(p.ByCategory)})
		}
		return out
	}
	return reportTrendsResponse{
		Day: points(tr.Day), Hour: points(tr.Hour),
		Previous: reportPreviousResponse{
			Total: tr.Previous.Total, ByCategory: categories(tr.Previous.ByCategory), Change: tr.ChangePercent,
		},
	}
}

// decisionResponse renders a decision; loc adds the local times and may be nil.
func decisionResponse(d *store.ReportDecision, loc *time.Location) *reportDecisionResponse {
	if d == nil {
		return nil
	}
	out := &reportDecisionResponse{
		ID: d.ID, Scope: d.Scope, Subject: d.Subject,
		RangeFrom: formatTimePtr(ptrTime(d.RangeFrom)), RangeTo: formatTimePtr(ptrTime(d.RangeTo)),
		Status: d.Status, Comment: d.Comment, Author: d.Author, CreatedAt: formatTime(d.CreatedAt),
	}
	if loc != nil {
		out.RangeFromLocal = localTimePtr(ptrTime(d.RangeFrom), loc)
		out.RangeToLocal = localTimePtr(ptrTime(d.RangeTo), loc)
		out.CreatedAtLocal = localTime(d.CreatedAt, loc)
	}
	return out
}

func ptrTime(t *time.Time) time.Time {
	if t == nil {
		return time.Time{}
	}
	return *t
}

func instanceRows(in []store.ReportInstanceRow, loc *time.Location) []reportInstanceRowResponse {
	out := make([]reportInstanceRowResponse, 0, len(in))
	for _, r := range in {
		out = append(out, reportInstanceRowResponse{
			InstanceID: r.InstanceID, Events: r.Events, Failed: r.Failed,
			FirstSeen: formatTimePtr(r.FirstSeen), LastSeen: formatTimePtr(r.LastSeen),
			FirstSeenLocal: localTimePtr(r.FirstSeen, loc), LastSeenLocal: localTimePtr(r.LastSeen, loc),
		})
	}
	return out
}

// reportErr maps the report store errors to their HTTP statuses.
func (s *server) reportErr(w http.ResponseWriter, err error, logMsg string) {
	switch {
	case errors.Is(err, store.ErrInvalidReportDecision):
		writeError(w, http.StatusBadRequest, err.Error())
	case errors.Is(err, store.ErrReportDecisionNotFound):
		writeError(w, http.StatusNotFound, "report decision not found")
	default:
		s.internalError(w, logMsg, err)
	}
}

// reportInputError is a client input error of a report request; the handler
// writes its message as the 400 body.
type reportInputError struct{ msg string }

func (e reportInputError) Error() string { return e.msg }

func reportInput(err error) error { return reportInputError{msg: err.Error()} }

// writeReportError maps a report error to its HTTP response.
func (s *server) writeReportError(w http.ResponseWriter, err error, logMsg string) {
	var in reportInputError
	if errors.As(err, &in) {
		writeError(w, http.StatusBadRequest, in.msg)
		return
	}
	s.internalError(w, logMsg, err)
}

// loadPrincipalReport validates the S2 filters and loads the principal report.
func (s *server) loadPrincipalReport(ctx context.Context, q url.Values) (reportPrincipalResponse, error) {
	if err := reports.RejectUnknown(q, "principal", "from", "to", "from_day", "to_day", "range", "timezone", "instance"); err != nil {
		return reportPrincipalResponse{}, reportInput(err)
	}
	principal := strings.TrimSpace(q.Get("principal"))
	if err := reports.ValidatePrincipal(principal); err != nil {
		return reportPrincipalResponse{}, reportInput(err)
	}
	win, err := s.reportWindow(ctx, q)
	if err != nil {
		return reportPrincipalResponse{}, err
	}
	rep, err := s.store.ReportPrincipal(ctx, store.ReportPrincipalParams{
		Principal: principal, InstanceID: strings.TrimSpace(q.Get("instance")), From: win.Current.From, To: win.Current.To,
		Location: win.Location, PreviousFrom: win.Previous.From, PreviousTo: win.Previous.To,
	})
	if err != nil {
		return reportPrincipalResponse{}, err
	}
	return reportPrincipalResponse{
		Range: rangeResponse(win), Principal: rep.Principal, Instance: rep.InstanceID,
		Summary: summaryResponse(rep.Summary, win.Location), TopActions: topResponses(rep.TopActions),
		TopObjects: topResponses(rep.TopObjects), TopDatabases: topResponses(rep.TopDatabases),
		TopClientHosts: topResponses(rep.TopClientHosts), ByInstance: instanceRows(rep.ByInstance, win.Location),
		ByInstanceTotal: rep.ByInstanceTotal, ByInstanceTruncated: rep.ByInstanceTotal > len(rep.ByInstance),
		Trends: trendsResponse(rep.Trends), LatestDecision: decisionResponse(rep.LatestDecision, win.Location),
	}, nil
}

func (s *server) handleReportPrincipal(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	out, err := s.loadPrincipalReport(r.Context(), r.URL.Query())
	if err != nil {
		s.writeReportError(w, err, "principal report failed")
		return
	}
	writeJSON(w, http.StatusOK, out)
}

// loadInstanceReport validates the S3 filters and loads the instance report.
func (s *server) loadInstanceReport(ctx context.Context, q url.Values) (reportInstanceResponse, error) {
	if err := reports.RejectUnknown(q, "instance", "from", "to", "from_day", "to_day", "range", "timezone"); err != nil {
		return reportInstanceResponse{}, reportInput(err)
	}
	win, err := s.reportWindow(ctx, q)
	if err != nil {
		return reportInstanceResponse{}, err
	}
	rep, err := s.store.ReportInstance(ctx, store.ReportInstanceParams{
		InstanceID: strings.TrimSpace(q.Get("instance")), From: win.Current.From, To: win.Current.To,
		Location: win.Location, PreviousFrom: win.Previous.From, PreviousTo: win.Previous.To,
	})
	if err != nil {
		return reportInstanceResponse{}, err
	}
	return reportInstanceResponse{
		Range: rangeResponse(win), Instance: rep.InstanceID, Summary: summaryResponse(rep.Summary, win.Location),
		TopPrincipals: topResponses(rep.TopPrincipals), TopObjects: topResponses(rep.TopObjects),
		TopFailedPrincipals: topResponses(rep.TopFailedPrincipals), TopFailedActions: topResponses(rep.TopFailedActions),
		Trends: trendsResponse(rep.Trends), LatestDecision: decisionResponse(rep.LatestDecision, win.Location),
	}, nil
}

func (s *server) handleReportInstance(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	out, err := s.loadInstanceReport(r.Context(), r.URL.Query())
	if err != nil {
		s.writeReportError(w, err, "instance report failed")
		return
	}
	writeJSON(w, http.StatusOK, out)
}

// loadRiskReport validates the S4 filters and runs the prepared risk query.
func (s *server) loadRiskReport(ctx context.Context, q url.Values) (riskReportResponse, error) {
	if err := reports.RejectUnknown(q, "preset", "from", "to", "from_day", "to_day", "range", "instance", "timezone", "dba"); err != nil {
		return riskReportResponse{}, reportInput(err)
	}
	preset := strings.TrimSpace(q.Get("preset"))
	if err := reports.ValidatePreset(preset); err != nil {
		return riskReportResponse{}, reportInput(err)
	}
	win, err := s.reportWindow(ctx, q)
	if err != nil {
		return riskReportResponse{}, err
	}
	rep, err := s.store.ReportRisk(ctx, store.ReportRiskParams{
		Preset: preset, InstanceID: strings.TrimSpace(q.Get("instance")), From: win.Current.From, To: win.Current.To,
		Location: win.Location, DBAPrincipals: reports.DBAPrincipals(q.Get("dba")),
	})
	if err != nil {
		return riskReportResponse{}, err
	}
	rows := make([]riskRowResponse, 0, len(rep.Rows))
	for _, row := range rep.Rows {
		rows = append(rows, riskRowResponse{
			EventID: row.EventID, OccurredAt: formatTime(row.OccurredAt), InstanceID: row.InstanceID,
			Principal: row.Principal, ClientHost: row.ClientHost, ObjectName: row.ObjectName,
			Action: row.Action, Reason: row.Reason, OccurredAtLocal: localTime(row.OccurredAt, win.Location),
			ReasonES: reports.ReasonLabel(row.Reason),
		})
	}
	return riskReportResponse{
		Preset: rep.Preset, Range: rangeResponse(win), Instance: rep.InstanceID,
		Rows: rows, Total: rep.Total, Limit: rep.Limit, LatestDecision: decisionResponse(rep.LatestDecision, win.Location),
	}, nil
}

func (s *server) handleReportRisk(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	out, err := s.loadRiskReport(r.Context(), r.URL.Query())
	if err != nil {
		s.writeReportError(w, err, "risk report failed")
		return
	}
	writeJSON(w, http.StatusOK, out)
}

type reportDecisionRequest struct {
	Scope     string `json:"scope"`
	Subject   string `json:"subject"`
	RangeFrom string `json:"range_from"`
	RangeTo   string `json:"range_to"`
	Status    string `json:"status"`
	Comment   string `json:"comment"`
}

func validDecisionScope(v string) bool {
	return v == store.ReportDecisionScopePrincipal || v == store.ReportDecisionScopeInstance || v == store.ReportDecisionScopeRisk
}

func validDecisionStatus(v string) bool {
	return v == store.ReportDecisionRevisado || v == store.ReportDecisionJustificado || v == store.ReportDecisionRequiereAccion
}

func (s *server) handleReportDecisions(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		s.listReportDecisions(w, r)
	case http.MethodPost:
		s.createReportDecision(w, r)
	default:
		methodNotAllowed(w, "GET, POST")
	}
}

func (s *server) listReportDecisions(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	if err := reports.RejectUnknown(q, "scope", "subject", "status", "pending", "limit", "offset", "timezone"); err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	loc, _, err := s.requestZone(r.Context(), q.Get("timezone"))
	if err != nil {
		s.writeReportError(w, err, "list report decisions failed")
		return
	}
	f := store.ReportDecisionFilter{Scope: strings.TrimSpace(q.Get("scope")), Subject: strings.TrimSpace(q.Get("subject")), Status: strings.TrimSpace(q.Get("status"))}
	if f.Scope != "" && !validDecisionScope(f.Scope) {
		writeError(w, http.StatusBadRequest, "scope must be principal, instance or risk")
		return
	}
	if f.Status != "" && !validDecisionStatus(f.Status) {
		writeError(w, http.StatusBadRequest, "status must be revisado, justificado or requiere_accion")
		return
	}
	if v := q.Get("pending"); v != "" {
		b, err := strconv.ParseBool(v)
		if err != nil {
			writeError(w, http.StatusBadRequest, "pending must be true or false")
			return
		}
		f.Pending = b
	}
	if f.Pending && f.Status != "" {
		writeError(w, http.StatusBadRequest, "status and pending cannot be combined")
		return
	}
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 {
			writeError(w, http.StatusBadRequest, "limit must be a positive integer")
			return
		}
		f.Limit = n
	}
	if f.Limit > store.MaxReportDecisionLimit {
		f.Limit = store.MaxReportDecisionLimit
	}
	if v := q.Get("offset"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			writeError(w, http.StatusBadRequest, "offset must be a non-negative integer")
			return
		}
		f.Offset = n
	}
	items, total, err := s.store.ListReportDecisions(r.Context(), f)
	if err != nil {
		s.reportErr(w, err, "list report decisions failed")
		return
	}
	out := reportDecisionsResponse{Items: make([]reportDecisionResponse, 0, len(items)), Total: total, Limit: f.Limit, Offset: f.Offset}
	if out.Limit == 0 {
		out.Limit = store.DefaultReportDecisionLimit
	}
	for i := range items {
		out.Items = append(out.Items, *decisionResponse(&items[i], loc))
	}
	writeJSON(w, http.StatusOK, out)
}

func (s *server) createReportDecision(w http.ResponseWriter, r *http.Request) {
	var req reportDecisionRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	d := store.ReportDecision{
		Scope: req.Scope, Subject: req.Subject, Status: req.Status, Comment: req.Comment,
		Author: actorName(r), CreatedAt: s.now(),
	}
	var err error
	if req.RangeFrom != "" || req.RangeTo != "" {
		var rng reports.Range
		rng, err = reports.ParseRange(req.RangeFrom, req.RangeTo)
		if err != nil {
			writeError(w, http.StatusBadRequest, err.Error())
			return
		}
		d.RangeFrom, d.RangeTo = &rng.From, &rng.To
	}
	d, err = s.store.CreateReportDecision(r.Context(), d)
	if err != nil {
		s.reportErr(w, err, "create report decision failed")
		return
	}
	writeJSON(w, http.StatusCreated, decisionResponse(&d, nil))
}

func (s *server) handleReportDecisionByID(w http.ResponseWriter, r *http.Request) {
	id := strings.TrimPrefix(r.URL.Path, "/api/reports/decisions/")
	if id == "" || strings.Contains(id, "/") {
		s.handleNotFound(w, r)
		return
	}
	if r.Method != http.MethodDelete {
		methodNotAllowed(w, "DELETE")
		return
	}
	if err := s.store.DeleteReportDecision(r.Context(), id); err != nil {
		s.reportErr(w, err, "delete report decision failed")
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
