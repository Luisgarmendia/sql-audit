package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"
)

// Exclusion scopes and limits.
const (
	ExclusionScopeGlobal   = "global"
	ExclusionScopeInstance = "instance"

	// MaxExclusionPatternLen is the maximum pattern length in characters.
	MaxExclusionPatternLen = 256
	// MaxExclusionParams is the number of conditions the enabled rules one
	// instance receives may add up to. The agent binds one SQL parameter per
	// condition and SQL Server allows 2100 per query; the rest is left to the
	// poll itself. The agent applies the same number.
	MaxExclusionParams = 2000
	// ExclusionPreviewSamples caps the samples returned by PreviewExclusion.
	ExclusionPreviewSamples = 5
)

var (
	// ErrInvalidExclusion is returned (wrapped) when a rule or pattern fails validation.
	ErrInvalidExclusion = errors.New("invalid exclusion")
	// ErrExclusionPreviewTooSlow is returned (wrapped) when a preview runs out of time.
	ErrExclusionPreviewTooSlow = errors.New("exclusion preview took too long")
	// ErrExclusionNotFound is returned when an exclusion rule does not exist.
	ErrExclusionNotFound = errors.New("exclusion rule not found")
	// ErrExclusionInstanceNotFound is returned when an instance-scoped rule names an unknown instance.
	ErrExclusionInstanceNotFound = errors.New("exclusion instance not found")
)

// ExclusionFields lists the fields a rule can match, in the order suggestions
// are reported.
var ExclusionFields = []string{"principal", "database", "action", "object", "client_host", "application", "host_name"}

// exclusionColumns maps a rule field to its audit_events column.
var exclusionColumns = map[string]string{
	"principal":   "principal",
	"database":    "database_name",
	"action":      "action",
	"object":      "object_name",
	"client_host": "client_host",
	"application": "application_name",
	"host_name":   "host_name",
}

// ExclusionCondition is one field and glob pattern.
type ExclusionCondition struct {
	Field   string `json:"field"`
	Pattern string `json:"pattern"`
}

// ExclusionRule is one noise-exclusion rule. InstanceID is nil for global
// rules. An event is excluded when every condition matches. A rule with one
// condition also carries it in Field and Pattern; with more, both are empty.
type ExclusionRule struct {
	ID         string
	Scope      string
	InstanceID *string
	Field      string
	Pattern    string
	Conditions []ExclusionCondition
	Enabled    bool
	Note       string
	CreatedAt  time.Time
	UpdatedAt  time.Time
	CreatedBy  string
	UpdatedBy  string
}

// AllConditions returns the rule's conditions, whichever form it was built in.
func (r ExclusionRule) AllConditions() []ExclusionCondition {
	if len(r.Conditions) > 0 {
		return r.Conditions
	}
	return []ExclusionCondition{{Field: r.Field, Pattern: r.Pattern}}
}

// ExclusionPatch holds the optional changes UpdateExclusion applies. Actor is
// who makes them.
type ExclusionPatch struct {
	Pattern    *string
	Conditions *[]ExclusionCondition
	Enabled    *bool
	Note       *string
	Actor      string
}

// ExclusionSample is one matching value of a previewed field with its event count.
type ExclusionSample struct {
	Value string
	Count int64
}

// ExclusionConditionCount is how many events one condition matches on its own.
type ExclusionConditionCount struct {
	Field   string
	Pattern string
	Matched int64
}

// Warning codes of an ExclusionPreview.
const (
	ExclusionWarnFailedLogins      = "failed_logins"
	ExclusionWarnPermissionChanges = "permission_changes"
	ExclusionWarnAuditChanges      = "audit_changes"
	// ExclusionWarnAdminAccount: every event of an account that has
	// administrative events (see administrativeEvent) would be hidden.
	ExclusionWarnAdminAccount = "admin_account"
	// ExclusionWarnMatchesAnyValue: a condition's pattern matches anything,
	// empty values included ("*").
	ExclusionWarnMatchesAnyValue = "matches_any_value"
)

// ExclusionWarning says what a rule would hide that needs attention. Accounts
// is set for ExclusionWarnAdminAccount, Fields for
// ExclusionWarnMatchesAnyValue.
type ExclusionWarning struct {
	Code     string
	Count    int64
	Accounts []string
	Fields   []string
}

// ExclusionAlarmRule is an enabled alarm rule that would lose Events events.
type ExclusionAlarmRule struct {
	ID     string
	Name   string
	Events int64
}

// ExclusionPreview is the effect a rule would have over stored events. Samples
// are the matched values of a one-condition rule; Events are the newest matched.
type ExclusionPreview struct {
	Matched    int64
	Total      int64
	Range      string
	Samples    []ExclusionSample
	Conditions []ExclusionConditionCount
	Events     []Event
	Warnings   []ExclusionWarning
	AlarmRules []ExclusionAlarmRule
}

// ExclusionSuggestion is one noisy value; Excluded is true when an enabled
// rule already matches it.
type ExclusionSuggestion struct {
	Value    string
	Count    int64
	Excluded bool
}

// ExclusionSuggestions are the noisiest values per field over a range.
type ExclusionSuggestions struct {
	Range  string
	Total  int64
	Fields map[string][]ExclusionSuggestion
}

func invalidExclusion(format string, args ...any) error {
	return fmt.Errorf("%w: %s", ErrInvalidExclusion, fmt.Sprintf(format, args...))
}

// ValidateExclusionPattern checks a glob pattern: non-empty, at most
// MaxExclusionPatternLen characters, no control characters.
func ValidateExclusionPattern(p string) error {
	if p == "" {
		return invalidExclusion("pattern must not be empty")
	}
	if utf8.RuneCountInString(p) > MaxExclusionPatternLen {
		return invalidExclusion("pattern must be at most %d characters", MaxExclusionPatternLen)
	}
	for _, r := range p {
		if unicode.IsControl(r) {
			return invalidExclusion("pattern must not contain control characters")
		}
	}
	return nil
}

func foldRunes(s string) []rune {
	rs := []rune(s)
	for i, r := range rs {
		if r >= 'A' && r <= 'Z' {
			rs[i] = r + ('a' - 'A')
		}
	}
	return rs
}

type globTok struct {
	lit  rune
	kind byte // 'l' literal, '*' any run, '?' exactly one
}

// parseGlob mirrors the agent's parser: '*' and '?' are wildcards, a literal
// '*', '?' or '[' is written "[*]", "[?]" or "[[]" (the only special bracket
// tokens; any other '[' is literal) and backslash is never special.
func parseGlob(pattern string) []globTok {
	rs := []rune(pattern)
	out := make([]globTok, 0, len(rs))
	for i := 0; i < len(rs); i++ {
		switch r := rs[i]; r {
		case '*':
			out = append(out, globTok{kind: '*'})
		case '?':
			out = append(out, globTok{kind: '?'})
		case '[':
			if i+2 < len(rs) && rs[i+2] == ']' && (rs[i+1] == '*' || rs[i+1] == '?' || rs[i+1] == '[') {
				out = append(out, globTok{kind: 'l', lit: rs[i+1]})
				i += 2
			} else {
				out = append(out, globTok{kind: 'l', lit: '['})
			}
		default:
			out = append(out, globTok{kind: 'l', lit: r})
		}
	}
	return out
}

// GlobMatch reports whether value matches the glob pattern: '*' matches any
// run of characters, '?' exactly one, "[*]", "[?]" and "[[]" the literal
// characters, everything else literally (same syntax as the agent). Matching
// is case-insensitive for ASCII letters, like SQLite LIKE, so it agrees with
// the SQL produced by GlobToLike. Exclusions are matched by exclusionMatch.
func GlobMatch(pattern, value string) bool {
	p, v := parseGlob(pattern), foldRunes(value)
	for i := range p {
		if p[i].kind == 'l' && p[i].lit >= 'A' && p[i].lit <= 'Z' {
			p[i].lit += 'a' - 'A'
		}
	}
	return globMatch(p, v)
}

// globMatch matches v against a parsed glob, both already folded.
func globMatch(p []globTok, v []rune) bool {
	pi, vi, star, mark := 0, 0, -1, 0
	for vi < len(v) {
		switch {
		case pi < len(p) && p[pi].kind == '*':
			star, mark = pi, vi
			pi++
		case pi < len(p) && (p[pi].kind == '?' || (p[pi].kind == 'l' && p[pi].lit == v[vi])):
			pi++
			vi++
		case star >= 0:
			mark++
			pi, vi = star+1, mark
		default:
			return false
		}
	}
	for pi < len(p) && p[pi].kind == '*' {
		pi++
	}
	return pi == len(p)
}

// GlobToLike translates a glob pattern (see GlobMatch) to a SQLite LIKE
// pattern for use with ESCAPE '\': '*' becomes '%', '?' becomes '_', and
// literal '%', '_' and '\' are escaped. '[' is a plain character in SQLite.
func GlobToLike(pattern string) string {
	var b strings.Builder
	for _, t := range parseGlob(pattern) {
		switch t.kind {
		case '*':
			b.WriteByte('%')
		case '?':
			b.WriteByte('_')
		default:
			if t.lit == '%' || t.lit == '_' || t.lit == '\\' {
				b.WriteByte('\\')
			}
			b.WriteRune(t.lit)
		}
	}
	return b.String()
}

// GlobToAuditLike translates a glob pattern (see GlobMatch) to a T-SQL LIKE
// pattern for a SQL Server audit WHERE predicate, which has no ESCAPE clause:
// '*' becomes '%', '?' becomes '_', and literal '%', '_' and '[' are written
// "[%]", "[_]" and "[[]". Quotes are not doubled here; the caller does that
// when it embeds the pattern in a string literal.
func GlobToAuditLike(pattern string) string {
	var b strings.Builder
	for _, t := range parseGlob(pattern) {
		switch {
		case t.kind == '*':
			b.WriteByte('%')
		case t.kind == '?':
			b.WriteByte('_')
		case t.lit == '%' || t.lit == '_' || t.lit == '[':
			b.WriteByte('[')
			b.WriteRune(t.lit)
			b.WriteByte(']')
		default:
			b.WriteRune(t.lit)
		}
	}
	return b.String()
}

// ServerSideExclusionField reports whether rules on field can be pushed into
// the SQL Server audit WHERE predicate. client_host, host_name and action stay
// in the agent: host_name is not reliably populated for every event and action
// is matched against the agent's own canonical action names.
func ServerSideExclusionField(field string) bool {
	switch field {
	case "principal", "database", "application", "object":
		return true
	}
	return false
}

func validateExclusionField(field string) error {
	if _, ok := exclusionColumns[field]; !ok {
		return invalidExclusion("field must be one of %s", strings.Join(ExclusionFields, ", "))
	}
	return nil
}

// normalizeExclusion validates the conditions of r, given either as Field and
// Pattern or as Conditions, and returns r in the form ExclusionRule documents.
func normalizeExclusion(r ExclusionRule) (ExclusionRule, error) {
	if len(r.Conditions) > 0 && (r.Field != "" || r.Pattern != "") {
		return r, invalidExclusion("use either field and pattern or conditions")
	}
	conds := r.AllConditions()
	if len(conds) > MaxExclusionParams {
		return r, invalidExclusion("a rule may hold at most %d conditions (SQL Server query parameters), this one has %d", MaxExclusionParams, len(conds))
	}
	seen := make(map[ExclusionCondition]bool, len(conds))
	for i, c := range conds {
		err := validateExclusionField(c.Field)
		if err == nil {
			err = ValidateExclusionPattern(c.Pattern)
		}
		if err == nil {
			err = rejectBlankPattern(c.Pattern)
		}
		if err != nil {
			if len(conds) > 1 {
				return r, fmt.Errorf("condition %d: %w", i+1, err)
			}
			return r, err
		}
		key := ExclusionCondition{c.Field, strings.TrimSpace(c.Pattern)}
		if seen[key] {
			return r, invalidExclusion("condition %d repeats %s %s", i+1, c.Field, c.Pattern)
		}
		seen[key] = true
	}
	r.Conditions = conds
	r.Field, r.Pattern = "", ""
	if len(conds) == 1 {
		r.Field, r.Pattern = conds[0].Field, conds[0].Pattern
	}
	return r, nil
}

// rejectBlankPattern rejects a pattern the agent would trim to nothing.
func rejectBlankPattern(p string) error {
	if strings.TrimSpace(p) == "" {
		return invalidExclusion("pattern must not be only spaces")
	}
	return nil
}

func validateExclusionScope(r ExclusionRule) error {
	switch r.Scope {
	case ExclusionScopeGlobal:
		if r.InstanceID != nil {
			return invalidExclusion("instance_id must not be set for global scope")
		}
	case ExclusionScopeInstance:
		if r.InstanceID == nil || *r.InstanceID == "" {
			return invalidExclusion("instance_id is required for instance scope")
		}
	default:
		return invalidExclusion("scope must be global or instance")
	}
	return nil
}

// A condition on a value the event does not have never matches, with one
// exception kept from before conditions existed: a one-condition rule on any
// field but host_name reads an absent value as empty text, so "*" matches it.
// An action is never absent.
func exclusionNeedsValue(field string, combined bool) bool {
	return field != "action" && (combined || field == "host_name")
}

func exclusionConditionMatches(c ExclusionCondition, value string, combined bool) bool {
	if strings.Trim(value, " ") == "" && exclusionNeedsValue(c.Field, combined) {
		return false
	}
	return exclusionMatch(c.Field == "object", c.Pattern, value)
}

// onlyTests reports whether every condition of r is on field.
func (r ExclusionRule) onlyTests(field string) bool {
	return !slices.ContainsFunc(r.AllConditions(), func(c ExclusionCondition) bool { return c.Field != field })
}

// excludesValue reports whether r hides every event whose field is value,
// which needs all of its conditions to be on that field. rawIDs are the raw
// action ids of the events with an action value; each event must match by its
// name or its id.
func (r ExclusionRule) excludesValue(field, value string, rawIDs ...string) bool {
	if !r.onlyTests(field) {
		return false
	}
	if len(rawIDs) == 0 {
		rawIDs = []string{value}
	}
	conds := r.AllConditions()
	for _, id := range rawIDs {
		for _, c := range conds {
			combined := len(conds) > 1
			if !exclusionConditionMatches(c, value, combined) && !(field == "action" && exclusionConditionMatches(c, id, combined)) {
				return false
			}
		}
	}
	return true
}

// rawActionIDs returns the distinct raw action ids behind each action value of
// the range.
func (s *Store) rawActionIDs(ctx context.Context, actions []ExclusionSample, where string, args []any) (map[string][]string, error) {
	names := make([]string, len(actions))
	for i, a := range actions {
		names[i] = a.Value
	}
	list, err := json.Marshal(names)
	if err != nil {
		return nil, fmt.Errorf("encode actions: %w", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT DISTINCT action, COALESCE(`+rawActionID+`, '') FROM audit_events WHERE `+where+
		` AND action IN (SELECT value FROM json_each(?))`, append(append([]any{}, args...), string(list))...)
	if err != nil {
		return nil, fmt.Errorf("read raw action ids: %w", err)
	}
	defer rows.Close()
	out := map[string][]string{}
	for rows.Next() {
		var action, id string
		if err := rows.Scan(&action, &id); err != nil {
			return nil, fmt.Errorf("scan raw action id: %w", err)
		}
		out[action] = append(out[action], id)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate raw action ids: %w", err)
	}
	return out, nil
}

// rawActionID is the action_id SQL Server reported, which the agent also
// matches; only raw keeps it. The agent writes it as raw's first key, which is
// read without parsing the rest.
const rawActionID = `CASE
	WHEN substr(raw, 1, 14) = '{"action_id":"' THEN substr(raw, 15, instr(substr(raw, 15, 16), '"') - 1)
	WHEN json_valid(raw) THEN json_extract(raw, '$.action_id') END`

// maxActionIDLen is the longest action_id SQL Server has.
const maxActionIDLen = 4

// canMatchActionID reports whether pattern is short enough for an action_id.
// Readings that expand or drop characters are only for non-ASCII text, which no
// id is.
func canMatchActionID(pattern string) bool {
	n := 0
	for _, t := range parseGlob(strings.TrimSpace(pattern)) {
		if t.kind != '*' && t.lit < utf8.RuneSelf {
			n++
		}
	}
	return n <= maxActionIDLen
}

// exclusionConditionSQL is exclusionConditionMatches over audit_events, plus
// the raw action id. The column comes from exclusionColumns, never from user
// input.
func exclusionConditionSQL(c ExclusionCondition, combined bool) (string, []any) {
	col := exclusionColumns[c.Field]
	object := "0"
	if c.Field == "object" {
		object = "1"
	}
	call := exclusionMatchFunc + "(" + object + ", ?, "
	test, args := call+col+")", []any{c.Pattern}
	if c.Field == "action" && canMatchActionID(c.Pattern) {
		test, args = "("+test+" OR "+call+rawActionID+"))", []any{c.Pattern, c.Pattern}
	}
	if exclusionNeedsValue(c.Field, combined) {
		test = "(TRIM(COALESCE(" + col + ", '')) <> '' AND " + test + ")"
	}
	return test, args
}

// joinAnd ANDs parts as a balanced tree: a flat chain of 1000 terms exceeds
// SQLite's expression depth limit.
func joinAnd(parts []string) string {
	if len(parts) == 1 {
		return parts[0]
	}
	return "(" + joinAnd(parts[:len(parts)/2]) + " AND " + joinAnd(parts[len(parts)/2:]) + ")"
}

const exclusionCols = `id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at, conditions, created_by, updated_by`

// CreateExclusion validates and stores r (ID and timestamps are assigned) and
// returns the stored rule. r.CreatedBy is who creates it. An unknown instance
// yields ErrExclusionInstanceNotFound.
func (s *Store) CreateExclusion(ctx context.Context, r ExclusionRule, now time.Time) (ExclusionRule, error) {
	if err := validateExclusionScope(r); err != nil {
		return ExclusionRule{}, err
	}
	r, err := normalizeExclusion(r)
	if err != nil {
		return ExclusionRule{}, err
	}
	if r.Scope == ExclusionScopeInstance {
		var n int
		if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM instances WHERE id = ?`, *r.InstanceID).Scan(&n); err != nil {
			return ExclusionRule{}, fmt.Errorf("check instance %s: %w", *r.InstanceID, err)
		}
		if n == 0 {
			return ExclusionRule{}, fmt.Errorf("create exclusion: instance %s: %w", *r.InstanceID, ErrExclusionInstanceNotFound)
		}
	}
	id, err := newID()
	if err != nil {
		return ExclusionRule{}, err
	}
	r.ID = id
	r.CreatedAt, r.UpdatedAt = now.UTC(), now.UTC()
	r.UpdatedBy = r.CreatedBy
	err = s.changeExclusion(ctx, "create", r.CreatedBy, r.UpdatedAt, func(tx *sql.Tx) (ExclusionRule, error) {
		if r.Enabled {
			if err := checkExclusionBudget(ctx, tx, r); err != nil {
				return r, err
			}
		}
		stored, err := storedConditions(r)
		if err != nil {
			return r, err
		}
		ts := r.CreatedAt.Format(timeLayout)
		_, err = tx.ExecContext(ctx, `INSERT INTO exclusion_rules (`+exclusionCols+`)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
			r.ID, r.Scope, r.InstanceID, r.Field, r.Pattern, r.Enabled, r.Note, ts, ts, stored, r.CreatedBy, r.UpdatedBy)
		return r, err
	})
	if err != nil {
		return ExclusionRule{}, fmt.Errorf("create exclusion %s: %w", r.ID, err)
	}
	return r, nil
}

// storedConditions is the conditions column: empty for a one-condition rule,
// which lives in field and pattern.
func storedConditions(r ExclusionRule) (string, error) {
	if len(r.Conditions) < 2 {
		return "", nil
	}
	b, err := json.Marshal(r.Conditions)
	if err != nil {
		return "", fmt.Errorf("encode conditions of exclusion %s: %w", r.ID, err)
	}
	return string(b), nil
}

// changeExclusion runs write and records who made the change, atomically.
// write returns the rule to record. The transaction takes the write lock when
// it begins, so what write reads cannot change before it commits.
func (s *Store) changeExclusion(ctx context.Context, action, actor string, at time.Time, write func(*sql.Tx) (ExclusionRule, error)) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("begin: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	r, err := write(tx)
	if err != nil {
		return err
	}
	snapshot, err := json.Marshal(struct {
		Scope      string               `json:"scope"`
		InstanceID *string              `json:"instance_id"`
		Conditions []ExclusionCondition `json:"conditions"`
		Enabled    bool                 `json:"enabled"`
		Note       string               `json:"note"`
	}{r.Scope, r.InstanceID, r.AllConditions(), r.Enabled, r.Note})
	if err != nil {
		return fmt.Errorf("encode exclusion %s: %w", r.ID, err)
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO exclusion_rule_changes (rule_id, action, actor, at, rule) VALUES (?, ?, ?, ?, ?)`,
		r.ID, action, actor, at.UTC().Format(timeLayout), string(snapshot)); err != nil {
		return fmt.Errorf("record change: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("commit: %w", err)
	}
	return nil
}

// checkExclusionBudget rejects enabling r when an instance would then receive
// more than MaxExclusionParams conditions. A global rule reaches every
// instance, so it is counted against the fullest one.
func checkExclusionBudget(ctx context.Context, tx *sql.Tx, r ExclusionRule) error {
	rows, err := tx.QueryContext(ctx, `SELECT instance_id, conditions FROM exclusion_rules WHERE enabled = 1 AND id <> ?`, r.ID)
	if err != nil {
		return fmt.Errorf("count exclusion conditions: %w", err)
	}
	defer rows.Close()
	global, per := 0, map[string]int{}
	for rows.Next() {
		var (
			inst   sql.NullString
			stored string
		)
		if err := rows.Scan(&inst, &stored); err != nil {
			return fmt.Errorf("count exclusion conditions: %w", err)
		}
		n := 1
		if stored != "" {
			var conds []ExclusionCondition
			if err := json.Unmarshal([]byte(stored), &conds); err != nil {
				return fmt.Errorf("decode exclusion conditions: %w", err)
			}
			n = len(conds)
		}
		if inst.Valid {
			per[inst.String] += n
		} else {
			global += n
		}
	}
	if err := rows.Err(); err != nil {
		return fmt.Errorf("count exclusion conditions: %w", err)
	}
	used := global
	if r.InstanceID != nil {
		used += per[*r.InstanceID]
	} else {
		most := 0
		for _, n := range per {
			most = max(most, n)
		}
		used += most
	}
	if need := len(r.AllConditions()); used+need > MaxExclusionParams {
		return invalidExclusion("too many exclusion conditions for one SQL Server query: %d of %d are already used by the enabled rules, %d available, this rule needs %d",
			used, MaxExclusionParams, max(MaxExclusionParams-used, 0), need)
	}
	return nil
}

func scanExclusion(sc interface{ Scan(...any) error }) (ExclusionRule, error) {
	var (
		r                ExclusionRule
		inst             sql.NullString
		cre, upd, stored string
	)
	if err := sc.Scan(&r.ID, &r.Scope, &inst, &r.Field, &r.Pattern, &r.Enabled, &r.Note, &cre, &upd,
		&stored, &r.CreatedBy, &r.UpdatedBy); err != nil {
		return ExclusionRule{}, err
	}
	if inst.Valid {
		v := inst.String
		r.InstanceID = &v
	}
	if stored == "" {
		r.Conditions = r.AllConditions()
	} else if err := json.Unmarshal([]byte(stored), &r.Conditions); err != nil {
		return ExclusionRule{}, fmt.Errorf("decode conditions of exclusion %s: %w", r.ID, err)
	}
	var err error
	if r.CreatedAt, err = time.Parse(timeLayout, cre); err != nil {
		return ExclusionRule{}, fmt.Errorf("parse created_at of exclusion %s: %w", r.ID, err)
	}
	if r.UpdatedAt, err = time.Parse(timeLayout, upd); err != nil {
		return ExclusionRule{}, fmt.Errorf("parse updated_at of exclusion %s: %w", r.ID, err)
	}
	return r, nil
}

func (s *Store) queryExclusions(ctx context.Context, where string, args ...any) ([]ExclusionRule, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+exclusionCols+` FROM exclusion_rules `+where+` ORDER BY created_at, rowid`, args...)
	if err != nil {
		return nil, fmt.Errorf("query exclusions: %w", err)
	}
	defer rows.Close()
	var out []ExclusionRule
	for rows.Next() {
		r, err := scanExclusion(rows)
		if err != nil {
			return nil, fmt.Errorf("scan exclusion: %w", err)
		}
		out = append(out, r)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate exclusions: %w", err)
	}
	return out, nil
}

// ListExclusions returns every rule, or only the global rules plus those of
// instanceID when it is non-empty, oldest first.
func (s *Store) ListExclusions(ctx context.Context, instanceID string) ([]ExclusionRule, error) {
	if instanceID == "" {
		return s.queryExclusions(ctx, "")
	}
	return s.queryExclusions(ctx, `WHERE scope = 'global' OR instance_id = ?`, instanceID)
}

// EffectiveExclusions returns the enabled global rules plus the enabled rules
// of instanceID, in a stable order (creation time, then insertion order).
func (s *Store) EffectiveExclusions(ctx context.Context, instanceID string) ([]ExclusionRule, error) {
	return s.queryExclusions(ctx, `WHERE enabled = 1 AND (scope = 'global' OR instance_id = ?)`, instanceID)
}

// GetExclusion returns the rule with id, or ErrExclusionNotFound.
func (s *Store) GetExclusion(ctx context.Context, id string) (ExclusionRule, error) {
	return getExclusion(ctx, s.db, id)
}

func getExclusion(ctx context.Context, q interface {
	QueryRowContext(context.Context, string, ...any) *sql.Row
}, id string) (ExclusionRule, error) {
	r, err := scanExclusion(q.QueryRowContext(ctx, `SELECT `+exclusionCols+` FROM exclusion_rules WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return ExclusionRule{}, fmt.Errorf("get exclusion %s: %w", id, ErrExclusionNotFound)
	}
	if err != nil {
		return ExclusionRule{}, fmt.Errorf("get exclusion %s: %w", id, err)
	}
	return r, nil
}

// UpdateExclusion applies the non-nil fields of p to the rule and returns it.
// Scope and instance are immutable; Pattern is for one-condition rules, while
// Conditions replaces them all. Only the columns sent are written. A rejected
// change leaves the rule unchanged.
func (s *Store) UpdateExclusion(ctx context.Context, id string, p ExclusionPatch, now time.Time) (ExclusionRule, error) {
	var r ExclusionRule
	err := s.changeExclusion(ctx, "update", p.Actor, now, func(tx *sql.Tx) (ExclusionRule, error) {
		var err error
		if r, err = getExclusion(ctx, tx, id); err != nil {
			return r, err
		}
		wasEnabled, had := r.Enabled, len(r.Conditions)
		r.UpdatedAt, r.UpdatedBy = now.UTC(), p.Actor
		sets := []string{"updated_at = ?", "updated_by = ?"}
		args := []any{r.UpdatedAt.Format(timeLayout), r.UpdatedBy}
		switch {
		case p.Pattern != nil && p.Conditions != nil:
			return r, invalidExclusion("use either pattern or conditions")
		case p.Pattern != nil:
			if had > 1 {
				return r, invalidExclusion("this rule has several conditions; change them with conditions")
			}
			if err := ValidateExclusionPattern(*p.Pattern); err != nil {
				return r, err
			}
			if err := rejectBlankPattern(*p.Pattern); err != nil {
				return r, err
			}
			r.Pattern = *p.Pattern
			r.Conditions = []ExclusionCondition{{Field: r.Field, Pattern: r.Pattern}}
			sets, args = append(sets, "pattern = ?"), append(args, r.Pattern)
		case p.Conditions != nil:
			if len(*p.Conditions) == 0 {
				return r, invalidExclusion("conditions must not be empty")
			}
			r.Field, r.Pattern, r.Conditions = "", "", *p.Conditions
			if r, err = normalizeExclusion(r); err != nil {
				return r, err
			}
			stored, err := storedConditions(r)
			if err != nil {
				return r, err
			}
			sets, args = append(sets, "field = ?", "pattern = ?", "conditions = ?"), append(args, r.Field, r.Pattern, stored)
		}
		if p.Enabled != nil {
			r.Enabled = *p.Enabled
			sets, args = append(sets, "enabled = ?"), append(args, r.Enabled)
		}
		if p.Note != nil {
			r.Note = *p.Note
			sets, args = append(sets, "note = ?"), append(args, r.Note)
		}
		if r.Enabled && (!wasEnabled || len(r.Conditions) > had) {
			if err := checkExclusionBudget(ctx, tx, r); err != nil {
				return r, err
			}
		}
		res, err := tx.ExecContext(ctx, `UPDATE exclusion_rules SET `+strings.Join(sets, ", ")+` WHERE id = ?`, append(args, id)...)
		return r, requireExclusionRow(res, err, "update exclusion "+id)
	})
	if err != nil {
		return ExclusionRule{}, err
	}
	return r, nil
}

// DeleteExclusion removes the rule with id on behalf of actor, or returns
// ErrExclusionNotFound.
func (s *Store) DeleteExclusion(ctx context.Context, id, actor string, now time.Time) error {
	return s.changeExclusion(ctx, "delete", actor, now, func(tx *sql.Tx) (ExclusionRule, error) {
		r, err := getExclusion(ctx, tx, id)
		if err != nil {
			return r, err
		}
		res, err := tx.ExecContext(ctx, `DELETE FROM exclusion_rules WHERE id = ?`, id)
		return r, requireExclusionRow(res, err, "delete exclusion "+id)
	})
}

func requireExclusionRow(res sql.Result, err error, what string) error {
	if err != nil {
		return fmt.Errorf("%s: %w", what, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("%s: %w", what, err)
	}
	if n == 0 {
		return fmt.Errorf("%s: %w", what, ErrExclusionNotFound)
	}
	return nil
}

// exclusionWindow resolves a range identifier ("" means 24h) to its canonical
// name and the shared WHERE clause over audit_events.
func exclusionWindow(rng, instanceID string, now time.Time) (string, string, []any, error) {
	if rng == "" {
		rng = DashboardRange24h
	}
	spec, ok := dashboardRanges[rng]
	if !ok {
		return "", "", nil, fmt.Errorf("%w: %q", ErrInvalidDashboardRange, rng)
	}
	where := `occurred_at >= ?`
	args := []any{now.UTC().Add(-spec.span).Format(timeLayout)}
	if instanceID != "" {
		where += ` AND instance_id = ?`
		args = append(args, instanceID)
	}
	return rng, where, args, nil
}

func (s *Store) countEvents(ctx context.Context, where string, args []any) (int64, error) {
	var n int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events WHERE `+where, args...).Scan(&n); err != nil {
		return 0, fmt.Errorf("count events: %w", err)
	}
	return n, nil
}

// topValues returns the most frequent non-empty values of column under where.
// column comes from exclusionColumns, never from user input.
func (s *Store) topValues(ctx context.Context, column, where string, args []any, limit int) ([]ExclusionSample, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+column+`, COUNT(*) AS c FROM audit_events WHERE `+where+
		` AND `+column+` IS NOT NULL AND `+column+` <> '' GROUP BY `+column+` ORDER BY c DESC, `+column+` LIMIT ?`,
		append(append([]any{}, args...), limit)...)
	if err != nil {
		return nil, fmt.Errorf("group %s: %w", column, err)
	}
	defer rows.Close()
	out := []ExclusionSample{}
	for rows.Next() {
		var x ExclusionSample
		if err := rows.Scan(&x.Value, &x.Count); err != nil {
			return nil, fmt.Errorf("scan %s: %w", column, err)
		}
		out = append(out, x)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate %s: %w", column, err)
	}
	return out, nil
}

// exclusionCountBatch is how many conditions one counting query evaluates.
const exclusionCountBatch = 200

// exclusionPreviewTimeout bounds a preview: its cost grows with the events of
// the range times the conditions.
var exclusionPreviewTimeout = 20 * time.Second

// PreviewExclusion reports what a rule (Field and Pattern, or Conditions)
// would hide among the stored events of the range, scoped to instanceID when
// non-empty. Matching runs in SQL so events are never loaded. A preview over
// exclusionPreviewTimeout yields ErrExclusionPreviewTooSlow.
func (s *Store) PreviewExclusion(ctx context.Context, rule ExclusionRule, instanceID, rng string, now time.Time) (ExclusionPreview, error) {
	bounded, cancel := context.WithTimeout(ctx, exclusionPreviewTimeout)
	defer cancel()
	out, err := s.previewExclusion(bounded, rule, instanceID, rng, now)
	// The driver reports an interrupted query in its own words, so the deadline
	// is read from the context.
	if err != nil && ctx.Err() == nil && errors.Is(bounded.Err(), context.DeadlineExceeded) {
		return ExclusionPreview{}, fmt.Errorf("%w after %s: use a shorter range, one instance or fewer conditions", ErrExclusionPreviewTooSlow, exclusionPreviewTimeout)
	}
	return out, err
}

func (s *Store) previewExclusion(ctx context.Context, rule ExclusionRule, instanceID, rng string, now time.Time) (ExclusionPreview, error) {
	rule, err := normalizeExclusion(rule)
	if err != nil {
		return ExclusionPreview{}, err
	}
	rng, where, args, err := exclusionWindow(rng, instanceID, now)
	if err != nil {
		return ExclusionPreview{}, err
	}
	total, err := s.countEvents(ctx, where, args)
	if err != nil {
		return ExclusionPreview{}, err
	}
	combined := len(rule.Conditions) > 1
	parts := make([]string, len(rule.Conditions))
	partArgs := make([][]any, len(rule.Conditions))
	var matchArgs []any
	for i, c := range rule.Conditions {
		parts[i], partArgs[i] = exclusionConditionSQL(c, combined)
		matchArgs = append(matchArgs, partArgs[i]...)
	}
	match := joinAnd(parts)
	out := ExclusionPreview{Total: total, Range: rng, Samples: []ExclusionSample{}}
	matchWhere := where + ` AND ` + match
	whereArgs := append(append([]any{}, args...), matchArgs...)
	if out.Matched, err = s.countEvents(ctx, matchWhere, whereArgs); err != nil {
		return ExclusionPreview{}, err
	}
	if out.Conditions, err = s.countExclusionConditions(ctx, rule.Conditions, parts, partArgs, where, args); err != nil {
		return ExclusionPreview{}, err
	}
	if !combined {
		col := exclusionColumns[rule.Field]
		if out.Samples, err = s.topValues(ctx, col, matchWhere, whereArgs, ExclusionPreviewSamples); err != nil {
			return ExclusionPreview{}, err
		}
	}
	if out.Events, err = s.exclusionEvents(ctx, matchWhere, whereArgs); err != nil {
		return ExclusionPreview{}, err
	}
	if out.Warnings, err = s.exclusionWarnings(ctx, match, matchArgs, where, args); err != nil {
		return ExclusionPreview{}, err
	}
	wide := ExclusionWarning{Code: ExclusionWarnMatchesAnyValue, Count: out.Matched}
	for _, c := range rule.Conditions {
		if exclusionMatch(false, c.Pattern, "") && !slices.Contains(wide.Fields, c.Field) {
			wide.Fields = append(wide.Fields, c.Field)
		}
	}
	if len(wide.Fields) > 0 {
		out.Warnings = append(out.Warnings, wide)
	}
	if out.AlarmRules, err = s.exclusionAlarmRules(ctx, rng, match, matchArgs, instanceID, now); err != nil {
		return ExclusionPreview{}, err
	}
	return out, nil
}

// countExclusionConditions counts each condition on its own, several per pass
// over the range.
func (s *Store) countExclusionConditions(ctx context.Context, conds []ExclusionCondition, parts []string, partArgs [][]any, where string, args []any) ([]ExclusionConditionCount, error) {
	out := make([]ExclusionConditionCount, len(conds))
	for from := 0; from < len(conds); from += exclusionCountBatch {
		to := min(from+exclusionCountBatch, len(conds))
		var (
			columns []string
			qargs   []any
			dest    []any
		)
		for i := from; i < to; i++ {
			out[i] = ExclusionConditionCount{Field: conds[i].Field, Pattern: conds[i].Pattern}
			columns = append(columns, "COALESCE(SUM("+parts[i]+"), 0)")
			qargs = append(qargs, partArgs[i]...)
			dest = append(dest, &out[i].Matched)
		}
		if err := s.db.QueryRowContext(ctx, `SELECT `+strings.Join(columns, ", ")+` FROM audit_events WHERE `+where,
			append(qargs, args...)...).Scan(dest...); err != nil {
			return nil, fmt.Errorf("count exclusion conditions: %w", err)
		}
	}
	return out, nil
}

func (s *Store) exclusionEvents(ctx context.Context, where string, args []any) ([]Event, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events WHERE `+where+
		` ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`, append(append([]any{}, args...), ExclusionPreviewSamples)...)
	if err != nil {
		return nil, fmt.Errorf("sample excluded events: %w", err)
	}
	defer rows.Close()
	out := []Event{}
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, fmt.Errorf("scan excluded event: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate excluded events: %w", err)
	}
	return out, nil
}

// administrativeEvent is the SQL test for evidence that an account is an
// administrator. The "admin" category is also the agent's catch-all (batch
// completion, transactions, state views, application audit writes), so its
// actions are listed one by one; a permission change counts unless any account
// can do it to itself or an application does it in normal work.
const administrativeEvent = `((category = 'permission' AND action NOT IN
	('CHANGE_OWN_PASSWORD', 'RESET_OWN_PASSWORD', 'IMPERSONATE'))
	OR (category = 'admin' AND action IN
	('ALTER_SETTINGS', 'ALTER_CONNECTION', 'ALTER_RESOURCES', 'ALTER_SERVER_STATE', 'ALTER_TRACE',
	'AUDIT_SESSION_CHANGED', 'AUDIT_SHUTDOWN_ON_FAILURE', 'TRACE_AUDIT_C2OFF', 'TRACE_AUDIT_C2ON',
	'TRACE_AUDIT_START', 'TRACE_AUDIT_STOP', 'BACKUP', 'BACKUP_LOG', 'RESTORE', 'BULK_ADMIN',
	'DATABASE_BULK_ADMIN', 'DBCC', 'FIREWALL_CHANGE', 'SERVER_CONTINUE', 'SERVER_PAUSED',
	'SERVER_SHUTDOWN', 'SERVER_STARTED', 'EXTERNAL_ACCESS_ASSEMBLY', 'UNSAFE_ASSEMBLY')))`

func (s *Store) exclusionWarnings(ctx context.Context, match string, matchArgs []any, where string, args []any) ([]ExclusionWarning, error) {
	var failed, permission, audit int64
	if err := s.db.QueryRowContext(ctx, `SELECT
		COALESCE(SUM(action = 'LOGIN_FAILED' OR (category = 'login' AND success = 0)), 0),
		COALESCE(SUM(category = 'permission'), 0),
		COALESCE(SUM(action LIKE '%AUDIT%' AND action <> 'USER_DEFINED_AUDIT'), 0)
		FROM audit_events WHERE `+where+` AND `+match,
		append(append([]any{}, args...), matchArgs...)...).Scan(&failed, &permission, &audit); err != nil {
		return nil, fmt.Errorf("count hidden sensitive events: %w", err)
	}
	out := []ExclusionWarning{}
	for _, w := range []ExclusionWarning{
		{Code: ExclusionWarnFailedLogins, Count: failed},
		{Code: ExclusionWarnPermissionChanges, Count: permission},
		{Code: ExclusionWarnAuditChanges, Count: audit},
	} {
		if w.Count > 0 {
			out = append(out, w)
		}
	}
	rows, err := s.db.QueryContext(ctx, `SELECT principal, COUNT(*) FROM audit_events WHERE `+where+
		` AND principal <> '' GROUP BY principal HAVING SUM(`+match+`) = COUNT(*)
		AND SUM(`+administrativeEvent+`) > 0 ORDER BY principal`,
		append(append([]any{}, args...), matchArgs...)...)
	if err != nil {
		return nil, fmt.Errorf("find hidden administrators: %w", err)
	}
	defer rows.Close()
	admin := ExclusionWarning{Code: ExclusionWarnAdminAccount}
	for rows.Next() {
		var (
			name string
			n    int64
		)
		if err := rows.Scan(&name, &n); err != nil {
			return nil, fmt.Errorf("scan hidden administrator: %w", err)
		}
		admin.Accounts = append(admin.Accounts, name)
		admin.Count += n
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate hidden administrators: %w", err)
	}
	if len(admin.Accounts) > 0 {
		out = append(out, admin)
	}
	return out, nil
}

// exclusionAlarmRules lists the enabled alarm rules that count events of the
// range which the exclusion would hide.
func (s *Store) exclusionAlarmRules(ctx context.Context, rng, match string, matchArgs []any, instanceID string, now time.Time) ([]ExclusionAlarmRule, error) {
	rules, err := s.ListRules(ctx)
	if err != nil {
		return nil, err
	}
	zoneName, err := s.LoadTimeZone(ctx)
	if err != nil {
		return nil, err
	}
	zone, err := time.LoadLocation(zoneName)
	if err != nil {
		return nil, fmt.Errorf("load time zone %q: %w", zoneName, err)
	}
	from := now.UTC().Add(-dashboardRanges[rng].span)
	out := []ExclusionAlarmRule{}
	for _, r := range rules {
		if !r.Enabled {
			continue
		}
		r.TimeZone = zone
		if r.FirstSeen != nil {
			if r.history, err = s.firstSeenHistory(ctx, r); err != nil {
				return nil, fmt.Errorf("alarm rule %s: %w", r.ID, err)
			}
		}
		// The upper bound is exclusive; include an event at now, as the totals do.
		conds, args, err := s.ruleConditions(ctx, r, from, now.UTC().Add(time.Nanosecond))
		if err != nil {
			return nil, fmt.Errorf("alarm rule %s: %w", r.ID, err)
		}
		if instanceID != "" {
			conds, args = append(conds, "instance_id = ?"), append(args, instanceID)
		}
		n, err := s.countEvents(ctx, strings.Join(conds, " AND ")+" AND "+match, append(args, matchArgs...))
		if err != nil {
			return nil, fmt.Errorf("alarm rule %s: %w", r.ID, err)
		}
		if n > 0 {
			out = append(out, ExclusionAlarmRule{ID: r.ID, Name: r.Name, Events: n})
		}
	}
	return out, nil
}

// SuggestExclusions returns, per field, the DashboardTopLimit noisiest values
// of the range (scoped to instanceID when non-empty), each flagged when an
// enabled global or instance rule already matches it.
func (s *Store) SuggestExclusions(ctx context.Context, instanceID, rng string, now time.Time) (ExclusionSuggestions, error) {
	rng, where, args, err := exclusionWindow(rng, instanceID, now)
	if err != nil {
		return ExclusionSuggestions{}, err
	}
	total, err := s.countEvents(ctx, where, args)
	if err != nil {
		return ExclusionSuggestions{}, err
	}
	rules, err := s.EffectiveExclusions(ctx, instanceID)
	if err != nil {
		return ExclusionSuggestions{}, err
	}
	out := ExclusionSuggestions{Range: rng, Total: total, Fields: make(map[string][]ExclusionSuggestion, len(ExclusionFields))}
	for _, field := range ExclusionFields {
		vals, err := s.topValues(ctx, exclusionColumns[field], where, args, DashboardTopLimit)
		if err != nil {
			return ExclusionSuggestions{}, err
		}
		var rawIDs map[string][]string
		if field == "action" && slices.ContainsFunc(rules, func(r ExclusionRule) bool { return r.onlyTests(field) }) {
			if rawIDs, err = s.rawActionIDs(ctx, vals, where, args); err != nil {
				return ExclusionSuggestions{}, err
			}
		}
		list := make([]ExclusionSuggestion, 0, len(vals))
		for _, v := range vals {
			sg := ExclusionSuggestion{Value: v.Value, Count: v.Count}
			for _, r := range rules {
				if r.excludesValue(field, v.Value, rawIDs[v.Value]...) {
					sg.Excluded = true
					break
				}
			}
			list = append(list, sg)
		}
		out.Fields[field] = list
	}
	return out, nil
}
