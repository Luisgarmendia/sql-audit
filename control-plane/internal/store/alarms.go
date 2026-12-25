package store

import (
	"context"
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
)

// Incident statuses.
const (
	IncidentOpen         = "open"
	IncidentAcknowledged = "acknowledged"
	IncidentResolved     = "resolved"
)

var (
	// ErrAlarmNotFound is returned when a rule or an incident in an eligible state does not exist.
	ErrAlarmNotFound = errors.New("alarm rule or incident not found")
	// ErrIncidentActive is returned when an incident is already open or acknowledged
	// for the same rule and group key.
	ErrIncidentActive = errors.New("incident already active for rule and group key")
	// ErrInvalidAlarmRule is wrapped by every alarm rule validation failure.
	ErrInvalidAlarmRule = errors.New("invalid alarm rule")
	// ErrTemplateActive is returned by CreateRule when a rule of that catalog
	// template already exists.
	ErrTemplateActive = errors.New("alarm template already active")
	// ErrInvalidAlarmRange is returned by PreviewAlarmRule for an unknown range.
	ErrInvalidAlarmRange = errors.New("invalid alarm range")
)

const (
	alarmPreviewGroupLimit  = 50
	alarmPreviewSampleLimit = 5
)

// groupColumns maps the allowed group_by fields to audit_events columns. Only
// these constants are ever interpolated into SQL.
var groupColumns = map[string]string{
	"principal":     "principal",
	"instance_id":   "instance_id",
	"database_name": "database_name",
	"client_host":   "client_host",
	"action":        "action",
	"object_name":   "object_name",
}

// AlarmRule is filter + group_by + threshold + window + notify action (S5).
type AlarmRule struct {
	ID             string
	Name           string
	Filter         AlarmFilter
	GroupBy        []string
	Threshold      int
	WindowSeconds  int
	SilenceMinutes int
	NotifyChannel  string
	NotifyTarget   string
	Enabled        bool
	CreatedAt      time.Time
	// TemplateID is the catalog template the rule was activated from, or "".
	// It is set on create only; UpdateRule keeps the stored value.
	TemplateID string
	// AfterFailures, when set, counts only successful logins that follow failures.
	AfterFailures *AlarmFailures
	// OutsideSchedule, when set, counts only events outside this weekly schedule.
	OutsideSchedule *AlarmSchedule
	// FirstSeen, when set, counts only first logins of a principal from a host.
	FirstSeen *AlarmFirstSeen
	// RowsOver, when set, counts only statements with more rows than this.
	RowsOver *int
	// Classified, when true, restricts the rule to events on tables with a
	// native sensitivity label or a followed-table label.
	Classified *bool
	// TimeZone is the zone OutsideSchedule is read in. It is not stored: the
	// caller sets the platform zone before counting events.
	TimeZone *time.Location
	// history, set by previews, replaces what FirstSeen learnt with the ids of
	// the events it would have alerted.
	history string
}

// Incident is an alarm occurrence for one rule and group key.
type Incident struct {
	ID          string
	RuleID      string
	GroupKey    string
	Status      string
	EventCount  int
	OpenedAt    time.Time
	LastEventAt time.Time
	ClosedAt    *time.Time
	NotifiedAt  *time.Time
	// Attribution of the acknowledge and resolve actions. Nil for incidents
	// that predate it, and ResolvedBy nil when the actor was not recorded.
	AcknowledgedBy *string
	AcknowledgedAt *time.Time
	ResolvedBy     *string
	ResolvedAt     *time.Time
	// Continuation after resolution (S2-S4). ClearedAt is set the first time
	// the group stops breaching after the resolution; EscalatedAt records the
	// one "still happening" notification.
	ClearedAt   *time.Time
	EscalatedAt *time.Time
}

// IncidentActorSystem is the actor recorded when the engine acts on an incident.
const IncidentActorSystem = "sistema"

// GroupCount is one group of matching events that reached the rule threshold.
type GroupCount struct {
	Key         string // JSON object of group_by field -> value, in group_by order
	Count       int
	LastEventAt time.Time
}

// AlarmPreviewGroup is one group of matching events in a preview window.
type AlarmPreviewGroup struct {
	Key       string // JSON object of group_by field -> value, in group_by order
	Count     int
	LastAt    time.Time
	Breaching bool
}

// AlarmPreview is the effect an alarm rule definition would have over stored events.
type AlarmPreview struct {
	From            time.Time
	To              time.Time
	Matched         int64
	Total           int64
	Groups          []AlarmPreviewGroup
	BreachingGroups int
	Sample          []Event
}

func newID() (string, error) {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		return "", fmt.Errorf("generate id: %w", err)
	}
	return hex.EncodeToString(b), nil
}

func validAlarmCategory(c string) bool {
	for _, allowed := range dashboardCategories {
		if c == allowed {
			return true
		}
	}
	return false
}

func validateRuleShape(r AlarmRule) error {
	if err := validateAlarmFilter(r.Filter); err != nil {
		return err
	}
	if r.Threshold <= 0 {
		return fmt.Errorf("%w: threshold must be positive, got %d", ErrInvalidAlarmRule, r.Threshold)
	}
	if r.WindowSeconds <= 0 {
		return fmt.Errorf("%w: window_seconds must be positive, got %d", ErrInvalidAlarmRule, r.WindowSeconds)
	}
	if len(r.GroupBy) == 0 {
		return fmt.Errorf("%w: group_by needs at least one field", ErrInvalidAlarmRule)
	}
	for _, g := range r.GroupBy {
		if _, ok := groupColumns[g]; !ok {
			return fmt.Errorf("%w: group_by field %q not allowed", ErrInvalidAlarmRule, g)
		}
	}
	return validateRuleConditions(r)
}

func validateRule(r AlarmRule) error {
	if strings.TrimSpace(r.Name) == "" {
		return fmt.Errorf("%w: name is required", ErrInvalidAlarmRule)
	}
	if r.SilenceMinutes < 0 {
		return fmt.Errorf("%w: silence_minutes must be non-negative, got %d", ErrInvalidAlarmRule, r.SilenceMinutes)
	}
	if err := validateWindowLimit(r); err != nil {
		return err
	}
	return validateRuleShape(r)
}

func validateWindowLimit(r AlarmRule) error {
	if r.WindowSeconds > maxRuleWindowSeconds {
		return fmt.Errorf("%w: window_seconds must be at most %d, got %d",
			ErrInvalidAlarmRule, maxRuleWindowSeconds, r.WindowSeconds)
	}
	return nil
}

// CreateRule validates and stores a rule, returning it with its generated id.
func (s *Store) CreateRule(ctx context.Context, r AlarmRule, now time.Time) (AlarmRule, error) {
	if err := validateRule(r); err != nil {
		return AlarmRule{}, fmt.Errorf("create alarm rule: %w", err)
	}
	id, err := newID()
	if err != nil {
		return AlarmRule{}, fmt.Errorf("create alarm rule: %w", err)
	}
	filter, err := json.Marshal(r.Filter)
	if err != nil {
		return AlarmRule{}, fmt.Errorf("encode filter: %w", err)
	}
	groupBy, err := json.Marshal(r.GroupBy)
	if err != nil {
		return AlarmRule{}, fmt.Errorf("encode group_by: %w", err)
	}
	failures, schedule, firstSeen, err := encodeConditions(r)
	if err != nil {
		return AlarmRule{}, err
	}
	r.ID, r.CreatedAt = id, now.UTC()
	_, err = s.db.ExecContext(ctx, `INSERT INTO alarm_rules (id, name, filter, group_by, threshold,
		window_seconds, silence_minutes, notify_channel, notify_target, enabled, created_at, template_key,
		after_failures, outside_schedule, first_seen, rows_over, classified)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		r.ID, r.Name, string(filter), string(groupBy), r.Threshold, r.WindowSeconds, r.SilenceMinutes,
		r.NotifyChannel, r.NotifyTarget, r.Enabled, r.CreatedAt.Format(timeLayout), nullIfEmpty(r.TemplateID), failures, schedule, firstSeen, r.RowsOver, optionalBoolInt(r.Classified))
	// ids are random, so only the template index can be violated
	if r.TemplateID != "" && isUniqueViolation(err) {
		return AlarmRule{}, fmt.Errorf("create alarm rule from template %s: %w", r.TemplateID, ErrTemplateActive)
	}
	if err != nil {
		return AlarmRule{}, fmt.Errorf("create alarm rule %s: %w", r.Name, err)
	}
	return r, nil
}

// UpdateRule validates and replaces the editable fields of r, keeping the
// rule's id and created_at. It returns the stored rule.
func (s *Store) UpdateRule(ctx context.Context, r AlarmRule) (AlarmRule, error) {
	if err := validateRule(r); err != nil {
		return AlarmRule{}, fmt.Errorf("update alarm rule: %w", err)
	}
	filter, err := json.Marshal(r.Filter)
	if err != nil {
		return AlarmRule{}, fmt.Errorf("encode filter: %w", err)
	}
	groupBy, err := json.Marshal(r.GroupBy)
	if err != nil {
		return AlarmRule{}, fmt.Errorf("encode group_by: %w", err)
	}
	failures, schedule, firstSeen, err := encodeConditions(r)
	if err != nil {
		return AlarmRule{}, err
	}
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_rules SET name = ?, filter = ?, group_by = ?, threshold = ?,
		window_seconds = ?, silence_minutes = ?, notify_channel = ?, notify_target = ?, enabled = ?,
		after_failures = ?, outside_schedule = ?, first_seen = ?, rows_over = ?, classified = ?
		WHERE id = ?`,
		r.Name, string(filter), string(groupBy), r.Threshold, r.WindowSeconds, r.SilenceMinutes,
		r.NotifyChannel, r.NotifyTarget, r.Enabled, failures, schedule, firstSeen, r.RowsOver, optionalBoolInt(r.Classified), r.ID)
	if err := requireOne(res, err, "update alarm rule "+r.ID); err != nil {
		return AlarmRule{}, err
	}
	return s.GetRule(ctx, r.ID)
}

// ListRules returns all rules, oldest first.
func (s *Store) ListRules(ctx context.Context) ([]AlarmRule, error) {
	return s.queryRules(ctx, "")
}

// GetRule returns the rule with id, or ErrAlarmNotFound.
func (s *Store) GetRule(ctx context.Context, id string) (AlarmRule, error) {
	rs, err := s.queryRules(ctx, "WHERE id = ?", id)
	if err != nil {
		return AlarmRule{}, err
	}
	if len(rs) == 0 {
		return AlarmRule{}, fmt.Errorf("get alarm rule %s: %w", id, ErrAlarmNotFound)
	}
	return rs[0], nil
}

func (s *Store) queryRules(ctx context.Context, where string, args ...any) ([]AlarmRule, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, name, filter, group_by, threshold, window_seconds,
		silence_minutes, notify_channel, notify_target, enabled, created_at, COALESCE(template_key, ''),
		after_failures, outside_schedule, first_seen, rows_over, classified FROM alarm_rules `+where+` ORDER BY created_at, id`, args...)
	if err != nil {
		return nil, fmt.Errorf("list alarm rules: %w", err)
	}
	defer rows.Close()
	var out []AlarmRule
	for rows.Next() {
		var r AlarmRule
		var filter, groupBy, created string
		var failures, schedule, firstSeen sql.NullString
		var rowsOver, classified sql.NullInt64
		if err := rows.Scan(&r.ID, &r.Name, &filter, &groupBy, &r.Threshold, &r.WindowSeconds,
			&r.SilenceMinutes, &r.NotifyChannel, &r.NotifyTarget, &r.Enabled, &created, &r.TemplateID,
			&failures, &schedule, &firstSeen, &rowsOver, &classified); err != nil {
			return nil, fmt.Errorf("scan alarm rule: %w", err)
		}
		if err := json.Unmarshal([]byte(filter), &r.Filter); err != nil {
			return nil, fmt.Errorf("decode filter of rule %s: %w", r.ID, err)
		}
		if err := json.Unmarshal([]byte(groupBy), &r.GroupBy); err != nil {
			return nil, fmt.Errorf("decode group_by of rule %s: %w", r.ID, err)
		}
		if failures.Valid {
			if err := json.Unmarshal([]byte(failures.String), &r.AfterFailures); err != nil {
				return nil, fmt.Errorf("decode after_failures of rule %s: %w", r.ID, err)
			}
		}
		if schedule.Valid {
			if err := json.Unmarshal([]byte(schedule.String), &r.OutsideSchedule); err != nil {
				return nil, fmt.Errorf("decode outside_schedule of rule %s: %w", r.ID, err)
			}
		}
		if firstSeen.Valid {
			if err := json.Unmarshal([]byte(firstSeen.String), &r.FirstSeen); err != nil {
				return nil, fmt.Errorf("decode first_seen of rule %s: %w", r.ID, err)
			}
		}
		if rowsOver.Valid {
			n := int(rowsOver.Int64)
			r.RowsOver = &n
		}
		if classified.Valid {
			b := classified.Int64 != 0
			r.Classified = &b
		}
		if r.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
			return nil, fmt.Errorf("parse created_at of rule %s: %w", r.ID, err)
		}
		out = append(out, r)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate alarm rules: %w", err)
	}
	return out, nil
}

func encodeConditions(r AlarmRule) (failures, schedule, firstSeen any, err error) {
	if failures, err = optionalJSON(r.AfterFailures); err != nil {
		return nil, nil, nil, fmt.Errorf("encode after_failures: %w", err)
	}
	if schedule, err = optionalJSON(r.OutsideSchedule); err != nil {
		return nil, nil, nil, fmt.Errorf("encode outside_schedule: %w", err)
	}
	if firstSeen, err = optionalJSON(r.FirstSeen); err != nil {
		return nil, nil, nil, fmt.Errorf("encode first_seen: %w", err)
	}
	return failures, schedule, firstSeen, nil
}

// optionalBoolInt encodes a nullable boolean column as SQLite 0/1 or NULL.
func optionalBoolInt(v *bool) any {
	if v == nil {
		return nil
	}
	if *v {
		return int64(1)
	}
	return int64(0)
}

func requireOne(res sql.Result, err error, what string) error {
	if err != nil {
		return fmt.Errorf("%s: %w", what, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("%s: %w", what, err)
	}
	if n == 0 {
		return fmt.Errorf("%s: %w", what, ErrAlarmNotFound)
	}
	return nil
}

// SetRuleEnabled enables or disables a rule.
func (s *Store) SetRuleEnabled(ctx context.Context, id string, enabled bool) error {
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_rules SET enabled = ? WHERE id = ?`, enabled, id)
	return requireOne(res, err, "set alarm rule "+id+" enabled")
}

// SetRuleSilenceMinutes updates the notification silence window of a rule.
func (s *Store) SetRuleSilenceMinutes(ctx context.Context, id string, minutes int) error {
	if minutes < 0 {
		return fmt.Errorf("set alarm rule %s silence_minutes: %w: silence_minutes must be non-negative, got %d", id, ErrInvalidAlarmRule, minutes)
	}
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_rules SET silence_minutes = ? WHERE id = ?`, minutes, id)
	return requireOne(res, err, "set alarm rule "+id+" silence_minutes")
}

// DeleteRule removes a rule and its incidents.
func (s *Store) DeleteRule(ctx context.Context, id string) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("delete alarm rule %s: %w", id, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `DELETE FROM incident_notes WHERE incident_id IN
		(SELECT id FROM alarm_incidents WHERE rule_id = ?)`, id); err != nil {
		return fmt.Errorf("delete incident notes of rule %s: %w", id, err)
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM alarm_incident_events WHERE incident_id IN
		(SELECT id FROM alarm_incidents WHERE rule_id = ?)`, id); err != nil {
		return fmt.Errorf("delete covered events of rule %s: %w", id, err)
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM alarm_incident_changes WHERE incident_id IN
		(SELECT id FROM alarm_incidents WHERE rule_id = ?)`, id); err != nil {
		return fmt.Errorf("delete covered changes of rule %s: %w", id, err)
	}
	for _, table := range []string{"alarm_first_seen", "alarm_first_seen_state"} {
		if _, err := tx.ExecContext(ctx, `DELETE FROM `+table+` WHERE rule_id = ?`, id); err != nil {
			return fmt.Errorf("delete %s of rule %s: %w", table, id, err)
		}
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM alarm_incidents WHERE rule_id = ?`, id); err != nil {
		return fmt.Errorf("delete incidents of rule %s: %w", id, err)
	}
	res, err := tx.ExecContext(ctx, `DELETE FROM alarm_rules WHERE id = ?`, id)
	if err := requireOne(res, err, "delete alarm rule "+id); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("delete alarm rule %s: %w", id, err)
	}
	return nil
}

func alarmGroupColumns(fields []string) []string {
	cols := make([]string, len(fields))
	for i, g := range fields {
		cols[i] = "COALESCE(" + groupColumns[g] + ", '')"
	}
	return cols
}

// CountGroups counts events matching the rule filter in [from, to), grouped by
// the rule's group_by fields, keeping only groups with count >= threshold.
func (s *Store) CountGroups(ctx context.Context, r AlarmRule, from, to time.Time) ([]GroupCount, error) {
	return s.CountGroupsFrom(ctx, r, from, to, r.Threshold)
}

// CountGroupsFrom counts events matching the rule filter in [from, to), grouped
// by the rule's group_by fields, keeping only groups with count >= minCount.
// CountGroups uses the rule threshold; the engine uses minCount 1 to know
// whether a group still has any matching event in the window.
func (s *Store) CountGroupsFrom(ctx context.Context, r AlarmRule, from, to time.Time, minCount int) ([]GroupCount, error) {
	if err := validateRuleShape(r); err != nil {
		return nil, fmt.Errorf("count groups: %w", err)
	}
	cols := alarmGroupColumns(r.GroupBy)
	selected, grouped := r.groupSQL()
	conds, args, err := s.ruleConditions(ctx, r, from, to)
	if err != nil {
		return nil, fmt.Errorf("count groups of rule %s: %w", r.ID, err)
	}
	conds, args = notResolvedConds(r, conds, args)
	args = append(args, minCount)
	countExpr := eventCountExpr(r)
	rows, err := s.db.QueryContext(ctx, "SELECT "+selected+", "+countExpr+", MAX(occurred_at) FROM audit_events WHERE "+
		strings.Join(conds, " AND ")+" GROUP BY "+grouped+" HAVING "+countExpr+" >= ? ORDER BY "+grouped, args...)
	if err != nil {
		return nil, fmt.Errorf("count groups of rule %s: %w", r.ID, err)
	}
	defer rows.Close()
	var out []GroupCount
	for rows.Next() {
		vals := make([]string, len(cols))
		dest := make([]any, 0, len(cols)+2)
		for i := range vals {
			dest = append(dest, &vals[i])
		}
		var g GroupCount
		var last string
		dest = append(dest, &g.Count, &last)
		if err := rows.Scan(dest...); err != nil {
			return nil, fmt.Errorf("scan group of rule %s: %w", r.ID, err)
		}
		if g.LastEventAt, err = time.Parse(timeLayout, last); err != nil {
			return nil, fmt.Errorf("parse last event of rule %s: %w", r.ID, err)
		}
		if g.Key, err = GroupKey(r.GroupBy, vals); err != nil {
			return nil, err
		}
		out = append(out, g)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate groups of rule %s: %w", r.ID, err)
	}
	if err := rows.Close(); err != nil {
		return nil, fmt.Errorf("close groups of rule %s: %w", r.ID, err)
	}
	if err := s.keepIncidentSpelling(ctx, r, out); err != nil {
		return nil, err
	}
	return out, nil
}

// FirstGroupEvent returns the earliest matching event of the group in [from, to),
// or the zero time when there is none. The engine uses it to prove whether a
// rule window after an incident was closed had no event at all.
func (s *Store) FirstGroupEvent(ctx context.Context, r AlarmRule, groupKey string, from, to time.Time) (time.Time, error) {
	if err := validateRuleShape(r); err != nil {
		return time.Time{}, fmt.Errorf("first group event: %w", err)
	}
	var values map[string]string
	if err := json.Unmarshal([]byte(groupKey), &values); err != nil {
		return time.Time{}, fmt.Errorf("decode group key %s: %w", groupKey, err)
	}
	conds, args, err := s.ruleConditions(ctx, r, from, to)
	if err != nil {
		return time.Time{}, fmt.Errorf("first group event of rule %s: %w", r.ID, err)
	}
	for _, field := range r.GroupBy {
		conds = append(conds, r.groupValueCond(field))
		args = append(args, values[field])
	}
	var first sql.NullString
	if err := s.db.QueryRowContext(ctx, "SELECT MIN(occurred_at) FROM audit_events WHERE "+
		strings.Join(conds, " AND "), args...).Scan(&first); err != nil {
		return time.Time{}, fmt.Errorf("first group event of rule %s: %w", r.ID, err)
	}
	if !first.Valid {
		return time.Time{}, nil
	}
	t, err := time.Parse(timeLayout, first.String)
	if err != nil {
		return time.Time{}, fmt.Errorf("parse first group event of rule %s: %w", r.ID, err)
	}
	return t, nil
}

var alarmPreviewRanges = map[string]time.Duration{
	"1h":  time.Hour,
	"24h": 24 * time.Hour,
	"7d":  7 * 24 * time.Hour,
	"30d": 30 * 24 * time.Hour,
}

// alarmPreviewRange resolves a preview range identifier ("" means 24h) to
// its [from, to) bounds relative to now. The all range starts at the earliest
// event in the filter's instance/database scope, or now when there is none.
func (s *Store) alarmPreviewRange(ctx context.Context, f AlarmFilter, rng string, now time.Time) (time.Time, time.Time, error) {
	if rng == "" {
		rng = "24h"
	}
	to := now.UTC()
	if rng == "all" {
		scope := AlarmFilter{Instance: f.Instance, Database: f.Database,
			InstanceMatch: f.InstanceMatch, DatabaseMatch: f.DatabaseMatch}
		scopeConds, scopeArgs := alarmFilterConditions(scope)
		where := ""
		if len(scopeConds) > 0 {
			where = "WHERE " + strings.Join(scopeConds, " AND ")
		}
		var earliest sql.NullString
		if err := s.db.QueryRowContext(ctx, `SELECT MIN(occurred_at) FROM audit_events `+where, scopeArgs...).Scan(&earliest); err != nil {
			return time.Time{}, time.Time{}, fmt.Errorf("preview alarm rule earliest event: %w", err)
		}
		from := to
		if earliest.Valid && earliest.String != "" {
			t, err := time.Parse(timeLayout, earliest.String)
			if err != nil {
				return time.Time{}, time.Time{}, fmt.Errorf("parse preview alarm rule earliest occurred_at: %w", err)
			}
			if t.Before(to) {
				from = t.UTC()
			}
		}
		return from, to, nil
	}
	span, ok := alarmPreviewRanges[rng]
	if !ok {
		return time.Time{}, time.Time{}, fmt.Errorf("preview alarm rule range %q: %w", rng, ErrInvalidAlarmRange)
	}
	return to.Add(-span), to, nil
}

// queryRuleEvents returns up to limit events counting for r in [from, to),
// newest first, plus the total number of matches.
func (s *Store) queryRuleEvents(ctx context.Context, r AlarmRule, from, to time.Time, limit int) ([]Event, int, error) {
	conds, args, err := s.ruleConditions(ctx, r, from, to)
	if err != nil {
		return nil, 0, err
	}
	where := "WHERE " + strings.Join(conds, " AND ")
	var total int64
	countExpr := eventCountExpr(r)
	if err := s.db.QueryRowContext(ctx, `SELECT `+countExpr+` FROM audit_events `+where, args...).Scan(&total); err != nil {
		return nil, 0, fmt.Errorf("count preview alarm rule events: %w", err)
	}
	query := `SELECT ` + eventColumns + ` FROM audit_events ` + where +
		` ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`
	queryArgs := append(append([]any{}, args...), limit)
	if r.RowsOver != nil {
		// One sample per logical batch (split parts count once).
		query = `SELECT ` + eventColumns + ` FROM audit_events WHERE rowid IN (
			SELECT MIN(rowid) FROM audit_events ` + where + `
			GROUP BY CASE WHEN json_valid(raw) THEN COALESCE(NULLIF(json_extract(raw, '$.sequence_group_id'), ''), id) ELSE id END)
			ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`
		queryArgs = append(append([]any{}, args...), limit)
	}
	rows, err := s.db.QueryContext(ctx, query, queryArgs...)
	if err != nil {
		return nil, 0, fmt.Errorf("query preview alarm rule events: %w", err)
	}
	defer rows.Close()
	var out []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, 0, fmt.Errorf("scan preview alarm rule event: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate preview alarm rule events: %w", err)
	}
	return out, int(total), nil
}

// PreviewAlarmRule reports the effect an alarm rule definition would have over
// stored events: matched and total counts plus a sample over the selected
// range, and grouped counts with breaching flags over the rule window ending at now.
func (s *Store) PreviewAlarmRule(ctx context.Context, r AlarmRule, rng string, now time.Time) (AlarmPreview, error) {
	if err := validateRuleShape(r); err != nil {
		return AlarmPreview{}, fmt.Errorf("preview alarm rule: %w", err)
	}
	if err := validateWindowLimit(r); err != nil {
		return AlarmPreview{}, fmt.Errorf("preview alarm rule: %w", err)
	}
	if r.TemplateID == "baseline" {
		return s.previewBaselineRule(ctx, r, rng, now)
	}
	from, to, err := s.alarmPreviewRange(ctx, r.Filter, rng, now)
	if err != nil {
		return AlarmPreview{}, err
	}
	if r.FirstSeen != nil {
		if r.history, err = s.firstSeenHistory(ctx, r); err != nil {
			return AlarmPreview{}, fmt.Errorf("preview alarm rule: %w", err)
		}
	}
	totalWhere, totalArgs := eventConditions(EventFilter{From: from, To: to, IncludeBatches: true}, false)
	var total int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events `+totalWhere, totalArgs...).Scan(&total); err != nil {
		return AlarmPreview{}, fmt.Errorf("preview alarm rule total: %w", err)
	}
	sample, matched, err := s.queryRuleEvents(ctx, r, from, to, alarmPreviewSampleLimit)
	if err != nil {
		return AlarmPreview{}, fmt.Errorf("preview alarm rule events: %w", err)
	}
	window := time.Duration(r.WindowSeconds) * time.Second
	groups, breachingGroups, err := s.previewAlarmGroups(ctx, r, to.Add(-window), to)
	if err != nil {
		return AlarmPreview{}, err
	}
	return AlarmPreview{
		From: from, To: to, Matched: int64(matched), Total: total,
		Groups: groups, BreachingGroups: breachingGroups, Sample: sample,
	}, nil
}

func (s *Store) previewAlarmGroups(ctx context.Context, r AlarmRule, from, to time.Time) ([]AlarmPreviewGroup, int, error) {
	cols := alarmGroupColumns(r.GroupBy)
	selected, grouped := r.groupSQL()
	conds, args, err := s.ruleConditions(ctx, r, from, to)
	if err != nil {
		return nil, 0, fmt.Errorf("preview alarm rule groups: %w", err)
	}
	where := strings.Join(conds, " AND ")
	groupArgs := append(append([]any{}, args...), alarmPreviewGroupLimit)
	countExpr := eventCountExpr(r)
	rows, err := s.db.QueryContext(ctx, "SELECT "+selected+", "+countExpr+", MAX(occurred_at) FROM audit_events WHERE "+
		where+" GROUP BY "+grouped+" ORDER BY "+countExpr+" DESC, "+grouped+" LIMIT ?", groupArgs...)
	if err != nil {
		return nil, 0, fmt.Errorf("preview alarm rule groups: %w", err)
	}
	defer rows.Close()
	out := []AlarmPreviewGroup{}
	for rows.Next() {
		vals := make([]string, len(cols))
		dest := make([]any, 0, len(cols)+2)
		for i := range vals {
			dest = append(dest, &vals[i])
		}
		var g AlarmPreviewGroup
		var last string
		dest = append(dest, &g.Count, &last)
		if err := rows.Scan(dest...); err != nil {
			return nil, 0, fmt.Errorf("scan preview alarm rule group: %w", err)
		}
		if g.LastAt, err = time.Parse(timeLayout, last); err != nil {
			return nil, 0, fmt.Errorf("parse preview alarm rule last_at: %w", err)
		}
		if g.Key, err = GroupKey(r.GroupBy, vals); err != nil {
			return nil, 0, err
		}
		g.Breaching = g.Count >= r.Threshold
		out = append(out, g)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate preview alarm rule groups: %w", err)
	}
	if err := rows.Close(); err != nil {
		return nil, 0, fmt.Errorf("close preview alarm rule groups: %w", err)
	}
	var breaching int
	countArgs := append(append([]any{}, args...), r.Threshold)
	if err := s.db.QueryRowContext(ctx, "SELECT COUNT(*) FROM (SELECT 1 FROM audit_events WHERE "+where+
		" GROUP BY "+grouped+" HAVING "+countExpr+" >= ?) AS breaching_groups", countArgs...).Scan(&breaching); err != nil {
		return nil, 0, fmt.Errorf("preview alarm rule breaching groups: %w", err)
	}
	return out, breaching, nil
}

// GroupKey renders group_by fields and their values as a JSON object, keeping field order.
func GroupKey(fields, values []string) (string, error) {
	var b strings.Builder
	b.WriteByte('{')
	for i, f := range fields {
		k, err := json.Marshal(f)
		if err != nil {
			return "", fmt.Errorf("encode group key: %w", err)
		}
		v, err := json.Marshal(values[i])
		if err != nil {
			return "", fmt.Errorf("encode group key: %w", err)
		}
		if i > 0 {
			b.WriteByte(',')
		}
		b.Write(k)
		b.WriteByte(':')
		b.Write(v)
	}
	b.WriteByte('}')
	return b.String(), nil
}

// OpenIncident opens an incident, or returns ErrIncidentActive if the rule
// already has an open or acknowledged incident for groupKey.
func (s *Store) OpenIncident(ctx context.Context, ruleID, groupKey string, count int, openedAt, lastEventAt time.Time) (Incident, error) {
	id, err := newID()
	if err != nil {
		return Incident{}, fmt.Errorf("open incident: %w", err)
	}
	opened := openedAt.UTC()
	last := lastEventAt.UTC()
	res, err := s.db.ExecContext(ctx, `INSERT INTO alarm_incidents
		(id, rule_id, group_key, status, event_count, opened_at, last_event_at)
		SELECT ?, ?, ?, ?, ?, ?, ? WHERE NOT EXISTS
		(SELECT 1 FROM alarm_incidents WHERE rule_id = ? AND group_key = ? AND status IN (?, ?))`,
		id, ruleID, groupKey, IncidentOpen, count, opened.Format(timeLayout), last.Format(timeLayout),
		ruleID, groupKey, IncidentOpen, IncidentAcknowledged)
	if err != nil {
		return Incident{}, fmt.Errorf("open incident for rule %s: %w", ruleID, err)
	}
	if n, err := res.RowsAffected(); err != nil {
		return Incident{}, fmt.Errorf("open incident for rule %s: %w", ruleID, err)
	} else if n == 0 {
		return Incident{}, fmt.Errorf("open incident for rule %s: %w", ruleID, ErrIncidentActive)
	}
	return Incident{ID: id, RuleID: ruleID, GroupKey: groupKey, Status: IncidentOpen,
		EventCount: count, OpenedAt: opened, LastEventAt: last}, nil
}

// UpdateIncident refreshes event_count and last_event_at of an active incident.
func (s *Store) UpdateIncident(ctx context.Context, id string, count int, lastEventAt time.Time) error {
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_incidents SET event_count = ?, last_event_at = ?
		WHERE id = ? AND status IN (?, ?)`, count, lastEventAt.UTC().Format(timeLayout), id,
		IncidentOpen, IncidentAcknowledged)
	return requireOne(res, err, "update incident "+id)
}

// AckIncident marks an open incident acknowledged without recording an actor.
func (s *Store) AckIncident(ctx context.Context, id string) error {
	return s.AckIncidentBy(ctx, id, "", time.Now())
}

// AckIncidentBy marks an open incident acknowledged by actor at at.
func (s *Store) AckIncidentBy(ctx context.Context, id, by string, at time.Time) error {
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_incidents SET status = ?, acknowledged_by = ?, acknowledged_at = ?
		WHERE id = ? AND status = ?`,
		IncidentAcknowledged, nullIfEmpty(by), at.UTC().Format(timeLayout), id, IncidentOpen)
	return requireOne(res, err, "acknowledge incident "+id)
}

func nullIfEmpty(v string) sql.NullString { return sql.NullString{String: v, Valid: v != ""} }

// LatestIncident returns the newest incident for a rule and group key, whatever
// its status, or nil when that rule has no incident for the group. It is a
// bounded (LIMIT 1) lookup.
func (s *Store) LatestIncident(ctx context.Context, ruleID, groupKey string) (*Incident, error) {
	is, err := s.queryIncidentsSuffix(ctx, "WHERE rule_id = ? AND group_key = ?", " DESC LIMIT 1", ruleID, groupKey)
	if err != nil {
		return nil, err
	}
	if len(is) == 0 {
		return nil, nil
	}
	return &is[0], nil
}

// ListLatestResolvedIncidents returns up to limit resolved incidents that are the
// newest incident of their rule and group key, newest first. The engine scans
// them to record cleared_at when a group is no longer breaching; the limit keeps
// the per-tick work bounded.
func (s *Store) ListLatestResolvedIncidents(ctx context.Context, ruleID string, limit int) ([]Incident, error) {
	if limit <= 0 {
		return nil, nil
	}
	return s.queryIncidentsSuffix(ctx, `WHERE rule_id = ? AND status = ? AND NOT EXISTS (
		SELECT 1 FROM alarm_incidents j
		WHERE j.rule_id = alarm_incidents.rule_id AND j.group_key = alarm_incidents.group_key
		AND (j.opened_at > alarm_incidents.opened_at
			OR (j.opened_at = alarm_incidents.opened_at AND j.id > alarm_incidents.id)))`,
		" LIMIT ?", ruleID, IncidentResolved, limit)
}

// ContinueIncident refreshes event_count and last_event_at of a resolved
// incident whose group keeps breaching. It is kept for compatibility; the
// engine no longer continues resolved incidents (covered events never count).
func (s *Store) ContinueIncident(ctx context.Context, id string, count int, lastEventAt time.Time) error {
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_incidents SET event_count = ?, last_event_at = ?
		WHERE id = ? AND status = ?`, count, lastEventAt.UTC().Format(timeLayout), id, IncidentResolved)
	return requireOne(res, err, "continue incident "+id)
}

// MarkIncidentCleared records when a resolved incident's group first stopped
// breaching. Repeating it keeps the first timestamp.
func (s *Store) MarkIncidentCleared(ctx context.Context, id string, at time.Time) error {
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_incidents SET cleared_at = COALESCE(cleared_at, ?)
		WHERE id = ? AND status = ?`, at.UTC().Format(timeLayout), id, IncidentResolved)
	return requireOne(res, err, "mark incident "+id+" cleared")
}

// MarkIncidentEscalated records the single "still happening" notification of a
// resolved incident. It is kept for compatibility; the engine no longer sends
// escalation notifications. Repeating it keeps the first timestamp.
func (s *Store) MarkIncidentEscalated(ctx context.Context, id string, at time.Time) error {
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_incidents SET escalated_at = COALESCE(escalated_at, ?)
		WHERE id = ? AND status = ?`, at.UTC().Format(timeLayout), id, IncidentResolved)
	return requireOne(res, err, "mark incident "+id+" escalated")
}

// MarkIncidentNotified records when a notification was sent for an incident.
func (s *Store) MarkIncidentNotified(ctx context.Context, id string, at time.Time) error {
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_incidents SET notified_at = ? WHERE id = ?`,
		at.UTC().Format(timeLayout), id)
	return requireOne(res, err, "mark incident "+id+" notified")
}

// LastNotifiedAt returns the most recent notification time for a rule and group
// key across all incidents, or nil when none has been sent.
func (s *Store) LastNotifiedAt(ctx context.Context, ruleID, groupKey string) (*time.Time, error) {
	var last sql.NullString
	if err := s.db.QueryRowContext(ctx, `SELECT MAX(notified_at) FROM alarm_incidents
		WHERE rule_id = ? AND group_key = ? AND notified_at IS NOT NULL`, ruleID, groupKey).Scan(&last); err != nil {
		return nil, fmt.Errorf("last notified at of rule %s group %s: %w", ruleID, groupKey, err)
	}
	if !last.Valid {
		return nil, nil
	}
	t, err := time.Parse(timeLayout, last.String)
	if err != nil {
		return nil, fmt.Errorf("parse last notified at of rule %s group %s: %w", ruleID, groupKey, err)
	}
	return &t, nil
}

// ResolveIncident closes an active incident at now without recording an actor.
func (s *Store) ResolveIncident(ctx context.Context, id string, now time.Time) error {
	return s.ResolveIncidentBy(ctx, id, "", now)
}

// ResolveIncidentBy closes an active incident at now, recording who did it.
func (s *Store) ResolveIncidentBy(ctx context.Context, id, by string, now time.Time) error {
	at := now.UTC().Format(timeLayout)
	res, err := s.db.ExecContext(ctx, `UPDATE alarm_incidents SET status = ?, closed_at = ?, resolved_by = ?, resolved_at = ?
		WHERE id = ? AND status IN (?, ?)`, IncidentResolved, at, nullIfEmpty(by), at, id,
		IncidentOpen, IncidentAcknowledged)
	return requireOne(res, err, "resolve incident "+id)
}

// ListIncidents returns incidents newest first, optionally limited to one rule
// (ruleID "") and to the given statuses (none = all).
func (s *Store) ListIncidents(ctx context.Context, ruleID string, statuses ...string) ([]Incident, error) {
	where := "WHERE 1 = 1"
	var args []any
	if ruleID != "" {
		where += " AND rule_id = ?"
		args = append(args, ruleID)
	}
	if len(statuses) > 0 {
		where += " AND status IN (?" + strings.Repeat(", ?", len(statuses)-1) + ")"
		for _, st := range statuses {
			args = append(args, st)
		}
	}
	return s.queryIncidents(ctx, where, args...)
}

// GetIncident returns the incident with id, or ErrAlarmNotFound.
func (s *Store) GetIncident(ctx context.Context, id string) (Incident, error) {
	is, err := s.queryIncidents(ctx, "WHERE id = ?", id)
	if err != nil {
		return Incident{}, err
	}
	if len(is) == 0 {
		return Incident{}, fmt.Errorf("get incident %s: %w", id, ErrAlarmNotFound)
	}
	return is[0], nil
}

func (s *Store) queryIncidents(ctx context.Context, where string, args ...any) ([]Incident, error) {
	return s.queryIncidentsSuffix(ctx, where, "", args...)
}

// queryIncidentsSuffix is queryIncidents plus a SQL suffix (LIMIT) after the
// fixed ordering, so every incident read shares one shape.
func (s *Store) queryIncidentsSuffix(ctx context.Context, where, suffix string, args ...any) ([]Incident, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, rule_id, group_key, status, event_count, opened_at, last_event_at, closed_at, notified_at,
		acknowledged_by, acknowledged_at, resolved_by, resolved_at, cleared_at, escalated_at
		FROM alarm_incidents `+where+" ORDER BY opened_at DESC, id"+suffix, args...)
	if err != nil {
		return nil, fmt.Errorf("list incidents: %w", err)
	}
	defer rows.Close()
	var out []Incident
	for rows.Next() {
		var i Incident
		var opened, last string
		var closed, notified, ackBy, ackAt, resBy, resAt, cleared, escalated sql.NullString
		if err := rows.Scan(&i.ID, &i.RuleID, &i.GroupKey, &i.Status, &i.EventCount, &opened, &last, &closed, &notified,
			&ackBy, &ackAt, &resBy, &resAt, &cleared, &escalated); err != nil {
			return nil, fmt.Errorf("scan incident: %w", err)
		}
		if i.OpenedAt, err = time.Parse(timeLayout, opened); err != nil {
			return nil, fmt.Errorf("parse opened_at of incident %s: %w", i.ID, err)
		}
		if i.LastEventAt, err = time.Parse(timeLayout, last); err != nil {
			return nil, fmt.Errorf("parse last_event_at of incident %s: %w", i.ID, err)
		}
		if closed.Valid {
			t, err := time.Parse(timeLayout, closed.String)
			if err != nil {
				return nil, fmt.Errorf("parse closed_at of incident %s: %w", i.ID, err)
			}
			i.ClosedAt = &t
		}
		if notified.Valid {
			t, err := time.Parse(timeLayout, notified.String)
			if err != nil {
				return nil, fmt.Errorf("parse notified_at of incident %s: %w", i.ID, err)
			}
			i.NotifiedAt = &t
		}
		if ackBy.Valid {
			i.AcknowledgedBy = &ackBy.String
		}
		if resBy.Valid {
			i.ResolvedBy = &resBy.String
		}
		if i.AcknowledgedAt, err = parseOptTime(ackAt, "acknowledged_at", i.ID); err != nil {
			return nil, err
		}
		if i.ResolvedAt, err = parseOptTime(resAt, "resolved_at", i.ID); err != nil {
			return nil, err
		}
		if i.ClearedAt, err = parseOptTime(cleared, "cleared_at", i.ID); err != nil {
			return nil, err
		}
		if i.EscalatedAt, err = parseOptTime(escalated, "escalated_at", i.ID); err != nil {
			return nil, err
		}
		out = append(out, i)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate incidents: %w", err)
	}
	return out, nil
}

func parseOptTime(v sql.NullString, column, incidentID string) (*time.Time, error) {
	if !v.Valid {
		return nil, nil
	}
	t, err := time.Parse(timeLayout, v.String)
	if err != nil {
		return nil, fmt.Errorf("parse %s of incident %s: %w", column, incidentID, err)
	}
	return &t, nil
}
