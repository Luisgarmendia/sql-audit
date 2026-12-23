package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"
)

// MaxReportDecisionComment is the longest decision comment, in characters.
const MaxReportDecisionComment = 2000

// Report decision scopes and statuses.
const (
	ReportDecisionScopePrincipal = "principal"
	ReportDecisionScopeInstance  = "instance"
	ReportDecisionScopeRisk      = "risk"

	ReportDecisionRevisado       = "revisado"
	ReportDecisionJustificado    = "justificado"
	ReportDecisionRequiereAccion = "requiere_accion"
)

var (
	// ErrInvalidReportDecision is returned (wrapped) when a decision fails validation.
	ErrInvalidReportDecision = errors.New("invalid report decision")
	// ErrReportDecisionNotFound is returned when a decision does not exist.
	ErrReportDecisionNotFound = errors.New("report decision not found")
)

// ReportDecision is one saved decision on a report subject.
type ReportDecision struct {
	ID        string
	Scope     string
	Subject   string
	RangeFrom *time.Time
	RangeTo   *time.Time
	Status    string
	Comment   string
	Author    string
	CreatedAt time.Time
}

// ReportDecisionFilter selects decisions for list. Empty fields apply no
// filter. Pending keeps only the latest decision of each subject when it still
// requires action; it cannot be combined with Status. Limit <= 0 uses 50 and is
// capped at 200; Offset must be >= 0.
type ReportDecisionFilter struct {
	Scope   string
	Subject string
	Status  string
	Pending bool
	Limit   int
	Offset  int
}

// ReportDecisionListLimit is the default and maximum page of decisions.
const (
	DefaultReportDecisionLimit = 50
	MaxReportDecisionLimit     = 200
)

func invalidReportDecision(format string, args ...any) error {
	return fmt.Errorf("%w: %s", ErrInvalidReportDecision, fmt.Sprintf(format, args...))
}

func validReportDecisionScope(scope string) bool {
	switch scope {
	case ReportDecisionScopePrincipal, ReportDecisionScopeInstance, ReportDecisionScopeRisk:
		return true
	}
	return false
}

func validReportDecisionStatus(status string) bool {
	switch status {
	case ReportDecisionRevisado, ReportDecisionJustificado, ReportDecisionRequiereAccion:
		return true
	}
	return false
}

// CreateReportDecision validates and stores a decision. ID and CreatedAt are
// generated when empty. The comment is trimmed and capped at
// MaxReportDecisionComment characters.
func (s *Store) CreateReportDecision(ctx context.Context, d ReportDecision) (ReportDecision, error) {
	d.Scope = strings.TrimSpace(d.Scope)
	d.Subject = strings.TrimSpace(d.Subject)
	d.Status = strings.TrimSpace(d.Status)
	d.Author = strings.TrimSpace(d.Author)
	d.Comment = strings.TrimSpace(d.Comment)
	if !validReportDecisionScope(d.Scope) {
		return ReportDecision{}, invalidReportDecision("scope must be principal, instance or risk")
	}
	if d.Subject == "" {
		return ReportDecision{}, invalidReportDecision("subject is required")
	}
	if !validReportDecisionStatus(d.Status) {
		return ReportDecision{}, invalidReportDecision("status must be revisado, justificado or requiere_accion")
	}
	if d.Author == "" {
		return ReportDecision{}, invalidReportDecision("author is required")
	}
	if utf8.RuneCountInString(d.Comment) > MaxReportDecisionComment {
		return ReportDecision{}, invalidReportDecision("comment must be at most %d characters", MaxReportDecisionComment)
	}
	if (d.RangeFrom == nil) != (d.RangeTo == nil) {
		return ReportDecision{}, invalidReportDecision("range_from and range_to must be set together")
	}
	if d.RangeFrom != nil && d.RangeTo.Before(*d.RangeFrom) {
		return ReportDecision{}, invalidReportDecision("range_to must not be before range_from")
	}
	if d.ID == "" {
		id, err := newID()
		if err != nil {
			return ReportDecision{}, fmt.Errorf("create report decision: %w", err)
		}
		d.ID = id
	}
	if d.CreatedAt.IsZero() {
		d.CreatedAt = time.Now().UTC()
	}
	d.CreatedAt = d.CreatedAt.UTC()
	_, err := s.db.ExecContext(ctx, `INSERT INTO report_decisions
		(id, scope, subject, range_from, range_to, status, comment, author, created_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		d.ID, d.Scope, d.Subject, decisionTimePtr(d.RangeFrom), decisionTimePtr(d.RangeTo),
		d.Status, d.Comment, d.Author, d.CreatedAt.Format(timeLayout))
	if err != nil {
		return ReportDecision{}, fmt.Errorf("create report decision: %w", err)
	}
	return d, nil
}

func decisionTimePtr(t *time.Time) any {
	if t == nil {
		return nil
	}
	return t.UTC().Format(timeLayout)
}

const reportDecisionColumns = `id, scope, subject, range_from, range_to, status, comment, author, created_at`

func scanReportDecision(sc interface{ Scan(...any) error }) (ReportDecision, error) {
	var d ReportDecision
	var from, to sql.NullString
	var created string
	if err := sc.Scan(&d.ID, &d.Scope, &d.Subject, &from, &to, &d.Status, &d.Comment, &d.Author, &created); err != nil {
		return ReportDecision{}, err
	}
	var err error
	if d.RangeFrom, err = scanDecisionTime(from); err != nil {
		return ReportDecision{}, err
	}
	if d.RangeTo, err = scanDecisionTime(to); err != nil {
		return ReportDecision{}, err
	}
	if d.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return ReportDecision{}, fmt.Errorf("parse created_at of decision %s: %w", d.ID, err)
	}
	return d, nil
}

func scanDecisionTime(v sql.NullString) (*time.Time, error) {
	if !v.Valid {
		return nil, nil
	}
	t, err := time.Parse(timeLayout, v.String)
	if err != nil {
		return nil, fmt.Errorf("parse decision range time %q: %w", v.String, err)
	}
	return &t, nil
}

// LatestReportDecision returns the newest decision of a subject, or nil when
// there is none.
func (s *Store) LatestReportDecision(ctx context.Context, scope, subject string) (*ReportDecision, error) {
	d, err := scanReportDecision(s.db.QueryRowContext(ctx, `SELECT `+reportDecisionColumns+`
		FROM report_decisions WHERE scope = ? AND subject = ?
		ORDER BY created_at DESC, rowid DESC LIMIT 1`, scope, subject))
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, fmt.Errorf("latest report decision %s/%s: %w", scope, subject, err)
	}
	return &d, nil
}

// ListReportDecisions returns decisions matching f, newest first, plus the
// total number of matches ignoring limit and offset.
func (s *Store) ListReportDecisions(ctx context.Context, f ReportDecisionFilter) ([]ReportDecision, int, error) {
	if f.Offset < 0 {
		return nil, 0, invalidReportDecision("offset must be non-negative")
	}
	if f.Scope != "" && !validReportDecisionScope(f.Scope) {
		return nil, 0, invalidReportDecision("scope must be principal, instance or risk")
	}
	if f.Status != "" && !validReportDecisionStatus(f.Status) {
		return nil, 0, invalidReportDecision("status must be revisado, justificado or requiere_accion")
	}
	if f.Pending && f.Status != "" {
		return nil, 0, invalidReportDecision("status and pending cannot be combined")
	}
	limit := f.Limit
	if limit <= 0 {
		limit = DefaultReportDecisionLimit
	}
	if limit > MaxReportDecisionLimit {
		limit = MaxReportDecisionLimit
	}
	var conds []string
	var args []any
	if f.Scope != "" {
		conds = append(conds, "d.scope = ?")
		args = append(args, f.Scope)
	}
	if f.Subject != "" {
		conds = append(conds, "d.subject = ?")
		args = append(args, f.Subject)
	}
	if f.Status != "" {
		conds = append(conds, "d.status = ?")
		args = append(args, f.Status)
	}
	if f.Pending {
		conds = append(conds, `d.status = ? AND NOT EXISTS (
			SELECT 1 FROM report_decisions n
			WHERE n.scope = d.scope AND n.subject = d.subject
				AND (n.created_at > d.created_at OR (n.created_at = d.created_at AND n.rowid > d.rowid)))`)
		args = append(args, ReportDecisionRequiereAccion)
	}
	where := ""
	if len(conds) > 0 {
		where = " WHERE " + strings.Join(conds, " AND ")
	}
	var total int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM report_decisions d`+where, args...).Scan(&total); err != nil {
		return nil, 0, fmt.Errorf("count report decisions: %w", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT `+reportDecisionColumns+` FROM report_decisions d`+where+`
		ORDER BY d.created_at DESC, d.rowid DESC LIMIT ? OFFSET ?`, append(args, limit, f.Offset)...)
	if err != nil {
		return nil, 0, fmt.Errorf("list report decisions: %w", err)
	}
	defer rows.Close()
	out := make([]ReportDecision, 0, limit)
	for rows.Next() {
		d, err := scanReportDecision(rows)
		if err != nil {
			return nil, 0, fmt.Errorf("scan report decision: %w", err)
		}
		out = append(out, d)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate report decisions: %w", err)
	}
	return out, total, nil
}

// DeleteReportDecision removes a decision by id, or returns
// ErrReportDecisionNotFound.
func (s *Store) DeleteReportDecision(ctx context.Context, id string) error {
	res, err := s.db.ExecContext(ctx, `DELETE FROM report_decisions WHERE id = ?`, id)
	if err != nil {
		return fmt.Errorf("delete report decision %s: %w", id, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("delete report decision %s: %w", id, err)
	}
	if n == 0 {
		return fmt.Errorf("delete report decision %s: %w", id, ErrReportDecisionNotFound)
	}
	return nil
}

// ---------------------------------------------------------------------------
// Management reports (S2-S5). The aggregation is done in SQL; the risk
// presets stream their candidate rows and keep at most ReportRiskLimit.

// ReportRiskLimit caps the risk rows returned by one query.
const ReportRiskLimit = 500

// ReportTopLimit caps each top list of a report.
const ReportTopLimit = 10

// ReportByInstanceLimit caps the per-instance breakdown.
const ReportByInstanceLimit = 100

// reportCategories are the categories reported by every report.
var reportCategories = []string{"login", "ddl", "dml", "permission", "admin"}

// ReportSummary is the headline count of a report.
type ReportSummary struct {
	Total            int64
	Failed           int64
	SuccessfulLogins int64
	FailedLogins     int64
	DDL              int64
	Permission       int64
	Admin            int64
	ByCategory       map[string]int64
	FirstSeen        time.Time
	LastSeen         time.Time
}

// ReportTop is one row of a top list.
type ReportTop struct {
	Value string
	Count int64
}

// ReportSeriesPoint is one local day or hour bucket of a report, half-open
// [Start, End) with both bounds in the report zone.
type ReportSeriesPoint struct {
	Start      time.Time
	End        time.Time
	Total      int64
	ByCategory map[string]int64
}

// ReportPrevious is the window the report is compared with.
type ReportPrevious struct {
	Total      int64
	ByCategory map[string]int64
}

// ReportTrends holds the day and hour series plus the previous-period
// comparison. ChangePercent has a "total" entry and one entry per category;
// a nil value means the previous count was zero.
type ReportTrends struct {
	Day           []ReportSeriesPoint
	Hour          []ReportSeriesPoint
	Previous      ReportPrevious
	ChangePercent map[string]*float64
}

// ReportInstanceRow is one row of the per-instance breakdown.
type ReportInstanceRow struct {
	InstanceID string
	Events     int64
	Failed     int64
	FirstSeen  time.Time
	LastSeen   time.Time
}

// ReportPrincipalParams selects the S2 report. Principal is a Noise glob;
// InstanceID "" covers every instance. Location is the zone of the day and
// hour buckets (nil means UTC). PreviousFrom and PreviousTo bound the compared
// window; when both are zero it is the same length immediately before From.
type ReportPrincipalParams struct {
	Principal    string
	InstanceID   string
	From, To     time.Time
	Location     *time.Location
	PreviousFrom time.Time
	PreviousTo   time.Time
}

// ReportPrincipal is the S2 report.
type ReportPrincipal struct {
	Principal      string
	InstanceID     string
	From, To       time.Time
	Summary        ReportSummary
	TopActions     []ReportTop
	TopObjects     []ReportTop
	TopDatabases   []ReportTop
	TopClientHosts []ReportTop
	ByInstance     []ReportInstanceRow
	// ByInstanceTotal counts every instance, including those ByInstance cuts.
	ByInstanceTotal int
	Trends          ReportTrends
	LatestDecision  *ReportDecision
}

// ReportInstanceParams selects the S3 report. InstanceID "" covers every
// instance. Location, PreviousFrom and PreviousTo are as in
// ReportPrincipalParams.
type ReportInstanceParams struct {
	InstanceID   string
	From, To     time.Time
	Location     *time.Location
	PreviousFrom time.Time
	PreviousTo   time.Time
}

// ReportInstance is the S3 report.
type ReportInstance struct {
	InstanceID          string
	From, To            time.Time
	Summary             ReportSummary
	TopPrincipals       []ReportTop
	TopObjects          []ReportTop
	TopFailedPrincipals []ReportTop
	TopFailedActions    []ReportTop
	Trends              ReportTrends
	LatestDecision      *ReportDecision
}

// ReportRiskParams selects the S4 prepared risk query. Location is the
// server-local zone of the off-hours preset (nil means UTC); DBAPrincipals is
// the allowlist of the non-DBA preset.
type ReportRiskParams struct {
	Preset        string
	InstanceID    string
	From, To      time.Time
	Location      *time.Location
	DBAPrincipals []string
}

// RiskRow is one match of a prepared risk query.
type RiskRow struct {
	EventID    string
	OccurredAt time.Time
	InstanceID string
	Principal  string
	ClientHost string
	ObjectName string
	Action     string
	Reason     string
}

// RiskReport is the S4 response.
type RiskReport struct {
	Preset         string
	InstanceID     string
	From, To       time.Time
	Rows           []RiskRow
	Total          int
	Limit          int
	LatestDecision *ReportDecision
}

// reportScope is the part of a filter shared by the report and its previous
// period.
type reportScope struct {
	InstanceID string
	Principal  string
	// exact is the literal principal to search in the principal index, or ""
	// when Principal has to be matched by LIKE alone.
	exact string
}

func (sc reportScope) conds(from, to time.Time) (string, []any) {
	var conds []string
	var args []any
	if sc.InstanceID != "" {
		conds = append(conds, "instance_id = ?")
		args = append(args, sc.InstanceID)
	}
	conds = append(conds, "occurred_at >= ?", "occurred_at < ?")
	args = append(args, from.UTC().Format(timeLayout), to.UTC().Format(timeLayout))
	if sc.exact != "" {
		// lower() folds ASCII only, like LIKE; the LIKE below stays the filter.
		conds = append(conds, "lower(principal) = lower(?)")
		args = append(args, sc.exact)
	}
	if sc.Principal != "" {
		conds = append(conds, `principal LIKE ? ESCAPE '\'`)
		args = append(args, GlobToLike(sc.Principal))
	}
	return "WHERE " + strings.Join(conds, " AND "), args
}

// globLiteral returns the only text a pattern without wildcards stands for. It
// reports false for wildcards and for NUL or U+FFFD, where LIKE matches more
// than equal text.
func globLiteral(pattern string) (string, bool) {
	var b strings.Builder
	for _, t := range parseGlob(pattern) {
		if t.kind != 'l' || t.lit == 0 || t.lit == utf8.RuneError {
			return "", false
		}
		b.WriteRune(t.lit)
	}
	return b.String(), true
}

// principalScope builds the filter of a principal report. LIKE stops at a NUL,
// so a stored "name\x00..." matches "name" too; while such a row exists the
// principal index cannot be used for that name.
func (s *Store) principalScope(ctx context.Context, principal, instanceID string) (reportScope, error) {
	sc := reportScope{InstanceID: instanceID, Principal: principal}
	literal, ok := globLiteral(principal)
	if !ok {
		return sc, nil
	}
	var truncated bool
	if err := s.db.QueryRowContext(ctx, nulSuffixedPrincipalSQL, literal+"\x00", literal+"\x01").Scan(&truncated); err != nil {
		return reportScope{}, fmt.Errorf("report principal scope: %w", err)
	}
	if !truncated {
		sc.exact = literal
	}
	return sc, nil
}

const nulSuffixedPrincipalSQL = `SELECT EXISTS (SELECT 1 FROM audit_events
	WHERE lower(principal) >= lower(?) AND lower(principal) < lower(?))`

func percentChange(previous, current int64) *float64 {
	if previous == 0 {
		return nil
	}
	v := float64(current-previous) / float64(previous) * 100
	return &v
}

func zeroCategories() map[string]int64 {
	out := make(map[string]int64, len(reportCategories))
	for _, c := range reportCategories {
		out[c] = 0
	}
	return out
}

func parseEventTime(v string) (time.Time, error) {
	t, err := time.Parse(timeLayout, v)
	if err != nil {
		return time.Time{}, fmt.Errorf("parse event time %q: %w", v, err)
	}
	return t, nil
}

// The report queries over audit_events; where comes from reportScope.conds.
func reportSummarySQL(where string) string {
	return `SELECT category, COUNT(*),
		COALESCE(SUM(CASE WHEN category = 'login' AND success = 1 THEN 1 ELSE 0 END), 0),
		COALESCE(SUM(CASE WHEN category = 'login' AND success = 0 THEN 1 ELSE 0 END), 0),
		COALESCE(SUM(CASE WHEN success = 0 THEN 1 ELSE 0 END), 0),
		MIN(occurred_at), MAX(occurred_at)
		FROM audit_events ` + where + ` GROUP BY category ORDER BY category`
}

func reportSeriesSQL(where string) string {
	return `SELECT substr(occurred_at, 1, 14), CAST(substr(occurred_at, 15, 2) AS INTEGER) / 15, category, COUNT(*)
		FROM audit_events ` + where + ` GROUP BY 1, 2, 3 ORDER BY 1, 2, 3`
}

func reportTopSQL(where, column string) string {
	return `SELECT ` + column + `, COUNT(*) c FROM audit_events ` + where + `
		AND ` + column + ` IS NOT NULL AND ` + column + ` <> ''
		GROUP BY ` + column + ` ORDER BY c DESC, ` + column + ` LIMIT ?`
}

func reportByInstanceSQL(where string) string {
	return `SELECT instance_id, COUNT(*),
		COALESCE(SUM(CASE WHEN success = 0 THEN 1 ELSE 0 END), 0), MIN(occurred_at), MAX(occurred_at)
		FROM audit_events ` + where + ` GROUP BY instance_id ORDER BY 2 DESC, instance_id LIMIT ?`
}

func reportInstanceCountSQL(where string) string {
	return `SELECT COUNT(DISTINCT instance_id) FROM audit_events ` + where
}

// reportSummary aggregates one window by category.
func (s *Store) reportSummary(ctx context.Context, where string, args []any) (ReportSummary, error) {
	rows, err := s.db.QueryContext(ctx, reportSummarySQL(where), args...)
	if err != nil {
		return ReportSummary{}, fmt.Errorf("report summary: %w", err)
	}
	defer rows.Close()
	out := ReportSummary{ByCategory: zeroCategories()}
	var minAt, maxAt sql.NullString
	for rows.Next() {
		var category string
		var n, okLogins, failedLogins, failed int64
		var lo, hi sql.NullString
		if err := rows.Scan(&category, &n, &okLogins, &failedLogins, &failed, &lo, &hi); err != nil {
			return ReportSummary{}, fmt.Errorf("scan report summary: %w", err)
		}
		out.Total += n
		out.ByCategory[category] = n
		out.SuccessfulLogins += okLogins
		out.FailedLogins += failedLogins
		out.Failed += failed
		if lo.Valid && (!minAt.Valid || lo.String < minAt.String) {
			minAt = lo
		}
		if hi.Valid && (!maxAt.Valid || hi.String > maxAt.String) {
			maxAt = hi
		}
	}
	if err := rows.Err(); err != nil {
		return ReportSummary{}, fmt.Errorf("iterate report summary: %w", err)
	}
	out.DDL = out.ByCategory["ddl"]
	out.Permission = out.ByCategory["permission"]
	out.Admin = out.ByCategory["admin"]
	var err2 error
	if minAt.Valid {
		if out.FirstSeen, err2 = parseEventTime(minAt.String); err2 != nil {
			return ReportSummary{}, err2
		}
	}
	if maxAt.Valid {
		if out.LastSeen, err2 = parseEventTime(maxAt.String); err2 != nil {
			return ReportSummary{}, err2
		}
	}
	return out, nil
}

// reportSeries groups a window into the local days and hours of loc. SQL
// groups by UTC quarter hour, the finest step of any current zone offset.
func (s *Store) reportSeries(ctx context.Context, where string, args []any, loc *time.Location) (day, hour []ReportSeriesPoint, err error) {
	rows, err := s.db.QueryContext(ctx, reportSeriesSQL(where), args...)
	if err != nil {
		return nil, nil, fmt.Errorf("report series: %w", err)
	}
	defer rows.Close()
	add := func(out []ReportSeriesPoint, start, end time.Time, category string, n int64) []ReportSeriesPoint {
		if len(out) == 0 || !out[len(out)-1].Start.Equal(start) {
			out = append(out, ReportSeriesPoint{Start: start.In(loc), End: end.In(loc), ByCategory: zeroCategories()})
		}
		pt := &out[len(out)-1]
		pt.Total += n
		pt.ByCategory[category] += n
		return out
	}
	for rows.Next() {
		var prefix, category string
		var quarter int
		var n int64
		if err := rows.Scan(&prefix, &quarter, &category, &n); err != nil {
			return nil, nil, fmt.Errorf("scan report series: %w", err)
		}
		at, err := time.Parse("2006-01-02T15:", prefix)
		if err != nil {
			return nil, nil, fmt.Errorf("parse report bucket %q: %w", prefix, err)
		}
		at = at.Add(time.Duration(quarter) * 15 * time.Minute)
		start, end := localDayBounds(at, loc)
		day = add(day, start, end, category, n)
		start, end = localHourBounds(at, loc)
		hour = add(hour, start, end, category, n)
	}
	if err := rows.Err(); err != nil {
		return nil, nil, fmt.Errorf("iterate report series: %w", err)
	}
	return day, hour, nil
}

// reportTrends computes the day/hour series and compares current, the summary
// of [from, to), with the previous window.
func (s *Store) reportTrends(ctx context.Context, sc reportScope, current ReportSummary, from, to, prevFrom, prevTo time.Time, loc *time.Location) (ReportTrends, error) {
	if loc == nil {
		loc = time.UTC
	}
	if prevFrom.IsZero() && prevTo.IsZero() {
		prevFrom, prevTo = from.Add(-to.Sub(from)), from
	}
	where, args := sc.conds(from, to)
	day, hour, err := s.reportSeries(ctx, where, args, loc)
	if err != nil {
		return ReportTrends{}, err
	}
	prevWhere, prevArgs := sc.conds(prevFrom, prevTo)
	prev, err := s.reportSummary(ctx, prevWhere, prevArgs)
	if err != nil {
		return ReportTrends{}, err
	}
	out := ReportTrends{Day: day, Hour: hour, Previous: ReportPrevious{Total: prev.Total, ByCategory: prev.ByCategory}, ChangePercent: map[string]*float64{}}
	out.ChangePercent["total"] = percentChange(prev.Total, current.Total)
	for _, c := range reportCategories {
		out.ChangePercent[c] = percentChange(prev.ByCategory[c], current.ByCategory[c])
	}
	return out, nil
}

// reportTop lists the most frequent non-empty values of column.
func (s *Store) reportTop(ctx context.Context, where string, args []any, column string) ([]ReportTop, error) {
	rows, err := s.db.QueryContext(ctx, reportTopSQL(where, column), append(args, ReportTopLimit)...)
	if err != nil {
		return nil, fmt.Errorf("report top %s: %w", column, err)
	}
	defer rows.Close()
	out := make([]ReportTop, 0, ReportTopLimit)
	for rows.Next() {
		var v string
		var n int64
		if err := rows.Scan(&v, &n); err != nil {
			return nil, fmt.Errorf("scan report top %s: %w", column, err)
		}
		out = append(out, ReportTop{Value: v, Count: n})
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate report top %s: %w", column, err)
	}
	return out, nil
}

// ReportPrincipal aggregates the S2 report for one principal glob.
func (s *Store) ReportPrincipal(ctx context.Context, p ReportPrincipalParams) (ReportPrincipal, error) {
	if strings.TrimSpace(p.Principal) == "" {
		return ReportPrincipal{}, fmt.Errorf("report principal: principal is required")
	}
	sc, err := s.principalScope(ctx, p.Principal, p.InstanceID)
	if err != nil {
		return ReportPrincipal{}, err
	}
	where, args := sc.conds(p.From, p.To)
	out := ReportPrincipal{Principal: p.Principal, InstanceID: p.InstanceID, From: p.From, To: p.To}
	if out.Summary, err = s.reportSummary(ctx, where, args); err != nil {
		return ReportPrincipal{}, err
	}
	for _, q := range []struct {
		column string
		dst    *[]ReportTop
	}{
		{"action", &out.TopActions},
		{"object_name", &out.TopObjects},
		{"database_name", &out.TopDatabases},
		{"client_host", &out.TopClientHosts},
	} {
		if *q.dst, err = s.reportTop(ctx, where, args, q.column); err != nil {
			return ReportPrincipal{}, err
		}
	}
	if out.ByInstance, err = s.reportByInstance(ctx, where, args); err != nil {
		return ReportPrincipal{}, err
	}
	out.ByInstanceTotal = len(out.ByInstance)
	if out.ByInstanceTotal == ReportByInstanceLimit {
		if err := s.db.QueryRowContext(ctx, reportInstanceCountSQL(where), args...).Scan(&out.ByInstanceTotal); err != nil {
			return ReportPrincipal{}, fmt.Errorf("count report instances: %w", err)
		}
	}
	if out.Trends, err = s.reportTrends(ctx, sc, out.Summary, p.From, p.To, p.PreviousFrom, p.PreviousTo, p.Location); err != nil {
		return ReportPrincipal{}, err
	}
	if out.LatestDecision, err = s.LatestReportDecision(ctx, ReportDecisionScopePrincipal, p.Principal); err != nil {
		return ReportPrincipal{}, err
	}
	return out, nil
}

func (s *Store) reportByInstance(ctx context.Context, where string, args []any) ([]ReportInstanceRow, error) {
	rows, err := s.db.QueryContext(ctx, reportByInstanceSQL(where), append(args, ReportByInstanceLimit)...)
	if err != nil {
		return nil, fmt.Errorf("report by instance: %w", err)
	}
	defer rows.Close()
	out := make([]ReportInstanceRow, 0, ReportByInstanceLimit)
	for rows.Next() {
		var r ReportInstanceRow
		var lo, hi string
		if err := rows.Scan(&r.InstanceID, &r.Events, &r.Failed, &lo, &hi); err != nil {
			return nil, fmt.Errorf("scan report by instance: %w", err)
		}
		if r.FirstSeen, err = parseEventTime(lo); err != nil {
			return nil, err
		}
		if r.LastSeen, err = parseEventTime(hi); err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate report by instance: %w", err)
	}
	return out, nil
}

// ReportInstance aggregates the S3 report.
func (s *Store) ReportInstance(ctx context.Context, p ReportInstanceParams) (ReportInstance, error) {
	sc := reportScope{InstanceID: p.InstanceID}
	where, args := sc.conds(p.From, p.To)
	out := ReportInstance{InstanceID: p.InstanceID, From: p.From, To: p.To}
	var err error
	if out.Summary, err = s.reportSummary(ctx, where, args); err != nil {
		return ReportInstance{}, err
	}
	if out.TopPrincipals, err = s.reportTop(ctx, where, args, "principal"); err != nil {
		return ReportInstance{}, err
	}
	if out.TopObjects, err = s.reportTop(ctx, where, args, "object_name"); err != nil {
		return ReportInstance{}, err
	}
	failedWhere := where + " AND success = 0"
	if out.TopFailedPrincipals, err = s.reportTop(ctx, failedWhere, args, "principal"); err != nil {
		return ReportInstance{}, err
	}
	if out.TopFailedActions, err = s.reportTop(ctx, failedWhere, args, "action"); err != nil {
		return ReportInstance{}, err
	}
	if out.Trends, err = s.reportTrends(ctx, sc, out.Summary, p.From, p.To, p.PreviousFrom, p.PreviousTo, p.Location); err != nil {
		return ReportInstance{}, err
	}
	subject := p.InstanceID
	if subject == "" {
		subject = "*"
	}
	if out.LatestDecision, err = s.LatestReportDecision(ctx, ReportDecisionScopeInstance, subject); err != nil {
		return ReportInstance{}, err
	}
	return out, nil
}

// ReportRisk runs one S4 prepared risk query.
func (s *Store) ReportRisk(ctx context.Context, p ReportRiskParams) (RiskReport, error) {
	valid := false
	for _, v := range []string{"brute_force_success", "off_hours_permission_change", "ddl_by_non_dba", "first_access_sensitive", "xp_cmdshell_use"} {
		valid = valid || p.Preset == v
	}
	if !valid {
		return RiskReport{}, fmt.Errorf("report risk: unknown preset %q", p.Preset)
	}
	sc := reportScope{InstanceID: p.InstanceID}
	where, args := sc.conds(p.From, p.To)
	out := RiskReport{Preset: p.Preset, InstanceID: p.InstanceID, From: p.From, To: p.To, Limit: ReportRiskLimit}
	var err error
	switch p.Preset {
	case "brute_force_success":
		out.Rows, out.Total, err = s.riskBruteForce(ctx, where, args)
	case "off_hours_permission_change":
		out.Rows, out.Total, err = s.riskOffHours(ctx, where, args, p.Location)
	case "ddl_by_non_dba":
		out.Rows, out.Total, err = s.riskDDLNonDBA(ctx, where, args, p.DBAPrincipals)
	case "first_access_sensitive":
		out.Rows, out.Total, err = s.riskFirstSensitive(ctx, where, args)
	case "xp_cmdshell_use":
		out.Rows, out.Total, err = s.riskXPCmdShell(ctx, where, args)
	}
	if err != nil {
		return RiskReport{}, err
	}
	if out.Rows == nil {
		out.Rows = []RiskRow{}
	}
	if out.LatestDecision, err = s.LatestReportDecision(ctx, ReportDecisionScopeRisk, p.Preset); err != nil {
		return RiskReport{}, err
	}
	return out, nil
}

func pruneFailures(ts []time.Time, before time.Time) []time.Time {
	i := 0
	for i < len(ts) && ts[i].Before(before) {
		i++
	}
	return ts[i:]
}

// riskRing keeps the newest limit rows of an ascending stream.
type riskRing struct {
	rows  []RiskRow
	start int
	limit int
}

func (r *riskRing) add(row RiskRow) {
	if len(r.rows) < r.limit {
		r.rows = append(r.rows, row)
		return
	}
	r.rows[r.start] = row
	r.start = (r.start + 1) % r.limit
}

func (r *riskRing) newestFirst() []RiskRow {
	if len(r.rows) < r.limit {
		for i, j := 0, len(r.rows)-1; i < j; i, j = i+1, j-1 {
			r.rows[i], r.rows[j] = r.rows[j], r.rows[i]
		}
		return r.rows
	}
	out := make([]RiskRow, 0, r.limit)
	for i := 0; i < r.limit; i++ {
		out = append(out, r.rows[(r.start+i)%r.limit])
	}
	for i, j := 0, len(out)-1; i < j; i, j = i+1, j-1 {
		out[i], out[j] = out[j], out[i]
	}
	return out
}

// riskBruteForce pairs a successful login with one or more failed logins of
// the same principal and client host in the previous five minutes, counted
// since their last success.
func (s *Store) riskBruteForce(ctx context.Context, where string, args []any) ([]RiskRow, int, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, occurred_at, instance_id, principal,
		COALESCE(client_host, ''), COALESCE(object_name, ''), action, success
		FROM audit_events `+where+` AND category = 'login' ORDER BY occurred_at, id`, args...)
	if err != nil {
		return nil, 0, fmt.Errorf("risk brute force: %w", err)
	}
	defer rows.Close()
	failures := map[string][]time.Time{}
	ring := riskRing{limit: ReportRiskLimit}
	total := 0
	for rows.Next() {
		var r RiskRow
		var at string
		var success bool
		if err := rows.Scan(&r.EventID, &at, &r.InstanceID, &r.Principal, &r.ClientHost, &r.ObjectName, &r.Action, &success); err != nil {
			return nil, 0, fmt.Errorf("scan risk brute force: %w", err)
		}
		if r.OccurredAt, err = parseEventTime(at); err != nil {
			return nil, 0, err
		}
		key := r.Principal + "\x00" + r.ClientHost
		window := r.OccurredAt.Add(-5 * time.Minute)
		failures[key] = pruneFailures(failures[key], window)
		if success && len(failures[key]) > 0 {
			total++
			r.Reason = fmt.Sprintf("%d failed login(s) within 5 minutes before", len(failures[key]))
			ring.add(r)
		}
		if success {
			// A success uses up the failures before it.
			delete(failures, key)
		} else {
			failures[key] = append(failures[key], r.OccurredAt)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate risk brute force: %w", err)
	}
	// The stream is oldest first; the report shows the newest matches first.
	return ring.newestFirst(), total, nil
}

func offHours(local time.Time) bool {
	if wd := local.Weekday(); wd == time.Saturday || wd == time.Sunday {
		return true
	}
	return local.Hour() < 8 || local.Hour() >= 18
}

// riskOffHours reports permission/admin changes outside Mon-Fri 08:00-18:00
// server local time.
func (s *Store) riskOffHours(ctx context.Context, where string, args []any, loc *time.Location) ([]RiskRow, int, error) {
	if loc == nil {
		loc = time.UTC
	}
	rows, err := s.db.QueryContext(ctx, `SELECT id, occurred_at, instance_id, principal,
		COALESCE(client_host, ''), COALESCE(object_name, ''), action
		FROM audit_events `+where+` AND category IN ('permission', 'admin')
		ORDER BY occurred_at DESC, id`, args...)
	if err != nil {
		return nil, 0, fmt.Errorf("risk off hours: %w", err)
	}
	defer rows.Close()
	var kept []RiskRow
	total := 0
	for rows.Next() {
		var r RiskRow
		var at string
		if err := rows.Scan(&r.EventID, &at, &r.InstanceID, &r.Principal, &r.ClientHost, &r.ObjectName, &r.Action); err != nil {
			return nil, 0, fmt.Errorf("scan risk off hours: %w", err)
		}
		if r.OccurredAt, err = parseEventTime(at); err != nil {
			return nil, 0, err
		}
		local := r.OccurredAt.In(loc)
		if !offHours(local) {
			continue
		}
		total++
		if len(kept) < ReportRiskLimit {
			r.Reason = fmt.Sprintf("%s %s outside Mon-Fri 08:00-18:00", local.Format("Mon 15:04"), loc)
			kept = append(kept, r)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate risk off hours: %w", err)
	}
	return kept, total, nil
}

func containsPrincipalFold(list []string, principal string) bool {
	for _, v := range list {
		if strings.EqualFold(v, principal) {
			return true
		}
	}
	return false
}

// riskDDLNonDBA reports DDL by principals outside the DBA allowlist.
func (s *Store) riskDDLNonDBA(ctx context.Context, where string, args []any, dba []string) ([]RiskRow, int, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, occurred_at, instance_id, principal,
		COALESCE(client_host, ''), COALESCE(object_name, ''), action
		FROM audit_events `+where+` AND category = 'ddl' ORDER BY occurred_at DESC, id`, args...)
	if err != nil {
		return nil, 0, fmt.Errorf("risk ddl non dba: %w", err)
	}
	defer rows.Close()
	var kept []RiskRow
	total := 0
	for rows.Next() {
		var r RiskRow
		var at string
		if err := rows.Scan(&r.EventID, &at, &r.InstanceID, &r.Principal, &r.ClientHost, &r.ObjectName, &r.Action); err != nil {
			return nil, 0, fmt.Errorf("scan risk ddl non dba: %w", err)
		}
		if r.OccurredAt, err = parseEventTime(at); err != nil {
			return nil, 0, err
		}
		if containsPrincipalFold(dba, r.Principal) {
			continue
		}
		total++
		if len(kept) < ReportRiskLimit {
			r.Reason = "DDL by non-DBA principal"
			kept = append(kept, r)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate risk ddl non dba: %w", err)
	}
	return kept, total, nil
}

// riskFirstSensitive reports the first event of each principal on a table
// marked sensitive in the inventory.
func (s *Store) riskFirstSensitive(ctx context.Context, where string, args []any) ([]RiskRow, int, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, occurred_at, instance_id, principal,
		COALESCE(client_host, ''), COALESCE(object_name, ''), action, COALESCE(database_name, '')
		FROM audit_events `+where+` AND EXISTS (
			SELECT 1 FROM inventory_columns ic
			WHERE ic.instance_id = audit_events.instance_id
				AND ic.database_name = audit_events.database_name
				AND LOWER(audit_events.object_name) = LOWER(ic.schema_name || '.' || ic.table_name)
				AND ic.sensitivity_label <> '')
		ORDER BY occurred_at, id`, args...)
	if err != nil {
		return nil, 0, fmt.Errorf("risk first sensitive: %w", err)
	}
	defer rows.Close()
	seen := map[string]bool{}
	var kept []RiskRow
	total := 0
	for rows.Next() {
		var r RiskRow
		var at, database string
		if err := rows.Scan(&r.EventID, &at, &r.InstanceID, &r.Principal, &r.ClientHost, &r.ObjectName, &r.Action, &database); err != nil {
			return nil, 0, fmt.Errorf("scan risk first sensitive: %w", err)
		}
		if r.OccurredAt, err = parseEventTime(at); err != nil {
			return nil, 0, err
		}
		key := r.InstanceID + "\x00" + database + "\x00" + r.Principal + "\x00" + strings.ToLower(r.ObjectName)
		if seen[key] {
			continue
		}
		seen[key] = true
		total++
		if len(kept) < ReportRiskLimit {
			r.Reason = "first access to sensitive table " + r.ObjectName
			kept = append(kept, r)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate risk first sensitive: %w", err)
	}
	return kept, total, nil
}

// riskXPCmdShell reports events whose action or statement mentions xp_cmdshell.
func (s *Store) riskXPCmdShell(ctx context.Context, where string, args []any) ([]RiskRow, int, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, occurred_at, instance_id, principal,
		COALESCE(client_host, ''), COALESCE(object_name, ''), action, COALESCE(statement, '')
		FROM audit_events `+where+` AND (LOWER(action) LIKE '%xp_cmdshell%' OR LOWER(COALESCE(statement, '')) LIKE '%xp_cmdshell%')
		ORDER BY occurred_at DESC, id`, args...)
	if err != nil {
		return nil, 0, fmt.Errorf("risk xp_cmdshell: %w", err)
	}
	defer rows.Close()
	var kept []RiskRow
	total := 0
	for rows.Next() {
		var r RiskRow
		var at, statement string
		if err := rows.Scan(&r.EventID, &at, &r.InstanceID, &r.Principal, &r.ClientHost, &r.ObjectName, &r.Action, &statement); err != nil {
			return nil, 0, fmt.Errorf("scan risk xp_cmdshell: %w", err)
		}
		if r.OccurredAt, err = parseEventTime(at); err != nil {
			return nil, 0, err
		}
		total++
		if len(kept) < ReportRiskLimit {
			if strings.Contains(strings.ToLower(statement), "xp_cmdshell") {
				r.Reason = "xp_cmdshell referenced in statement"
			} else {
				r.Reason = "xp_cmdshell action"
			}
			kept = append(kept, r)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate risk xp_cmdshell: %w", err)
	}
	return kept, total, nil
}
