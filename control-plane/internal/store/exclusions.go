package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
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
	// ExclusionPreviewSamples caps the samples returned by PreviewExclusion.
	ExclusionPreviewSamples = 5
)

var (
	// ErrInvalidExclusion is returned (wrapped) when a rule or pattern fails validation.
	ErrInvalidExclusion = errors.New("invalid exclusion")
	// ErrExclusionNotFound is returned when an exclusion rule does not exist.
	ErrExclusionNotFound = errors.New("exclusion rule not found")
	// ErrExclusionInstanceNotFound is returned when an instance-scoped rule names an unknown instance.
	ErrExclusionInstanceNotFound = errors.New("exclusion instance not found")
)

// ExclusionFields lists the fields a rule can match, in the order suggestions
// are reported.
var ExclusionFields = []string{"principal", "database", "action", "object", "client_host", "application"}

// exclusionColumns maps a rule field to its audit_events column.
var exclusionColumns = map[string]string{
	"principal":   "principal",
	"database":    "database_name",
	"action":      "action",
	"object":      "object_name",
	"client_host": "client_host",
	"application": "application_name",
}

// ExclusionRule is one noise-exclusion rule. InstanceID is nil for global rules.
type ExclusionRule struct {
	ID         string
	Scope      string
	InstanceID *string
	Field      string
	Pattern    string
	Enabled    bool
	Note       string
	CreatedAt  time.Time
	UpdatedAt  time.Time
}

// ExclusionPatch holds the optional changes UpdateExclusion applies.
type ExclusionPatch struct {
	Pattern *string
	Enabled *bool
	Note    *string
}

// ExclusionSample is one matching value of a previewed field with its event count.
type ExclusionSample struct {
	Value string
	Count int64
}

// ExclusionPreview is the effect a pattern would have over stored events.
type ExclusionPreview struct {
	Matched int64
	Total   int64
	Range   string
	Samples []ExclusionSample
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
// the SQL produced by GlobToLike.
func GlobMatch(pattern, value string) bool {
	p, v := parseGlob(pattern), foldRunes(value)
	for i := range p {
		if p[i].kind == 'l' && p[i].lit >= 'A' && p[i].lit <= 'Z' {
			p[i].lit += 'a' - 'A'
		}
	}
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
// the SQL Server audit WHERE predicate. client_host and action stay in the
// agent: host_name is not reliably populated for every event and action is
// matched against the agent's own canonical action names.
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

func validateExclusionRule(r ExclusionRule) error {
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
	if err := validateExclusionField(r.Field); err != nil {
		return err
	}
	return ValidateExclusionPattern(r.Pattern)
}

const exclusionCols = `id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at`

// CreateExclusion validates and stores r (ID and timestamps are assigned) and
// returns the stored rule. An unknown instance yields ErrExclusionInstanceNotFound.
func (s *Store) CreateExclusion(ctx context.Context, r ExclusionRule, now time.Time) (ExclusionRule, error) {
	if err := validateExclusionRule(r); err != nil {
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
	ts := r.CreatedAt.Format(timeLayout)
	if _, err := s.db.ExecContext(ctx, `INSERT INTO exclusion_rules (`+exclusionCols+`)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		r.ID, r.Scope, r.InstanceID, r.Field, r.Pattern, r.Enabled, r.Note, ts, ts); err != nil {
		return ExclusionRule{}, fmt.Errorf("create exclusion %s: %w", r.ID, err)
	}
	return r, nil
}

func scanExclusion(sc interface{ Scan(...any) error }) (ExclusionRule, error) {
	var (
		r        ExclusionRule
		inst     sql.NullString
		cre, upd string
	)
	if err := sc.Scan(&r.ID, &r.Scope, &inst, &r.Field, &r.Pattern, &r.Enabled, &r.Note, &cre, &upd); err != nil {
		return ExclusionRule{}, err
	}
	if inst.Valid {
		v := inst.String
		r.InstanceID = &v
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
	r, err := scanExclusion(s.db.QueryRowContext(ctx, `SELECT `+exclusionCols+` FROM exclusion_rules WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return ExclusionRule{}, fmt.Errorf("get exclusion %s: %w", id, ErrExclusionNotFound)
	}
	if err != nil {
		return ExclusionRule{}, fmt.Errorf("get exclusion %s: %w", id, err)
	}
	return r, nil
}

// UpdateExclusion applies the non-nil fields of p to the rule and returns it.
// Scope, instance and field are immutable. An invalid pattern leaves the rule unchanged.
func (s *Store) UpdateExclusion(ctx context.Context, id string, p ExclusionPatch, now time.Time) (ExclusionRule, error) {
	r, err := s.GetExclusion(ctx, id)
	if err != nil {
		return ExclusionRule{}, err
	}
	if p.Pattern != nil {
		if err := ValidateExclusionPattern(*p.Pattern); err != nil {
			return ExclusionRule{}, err
		}
		r.Pattern = *p.Pattern
	}
	if p.Enabled != nil {
		r.Enabled = *p.Enabled
	}
	if p.Note != nil {
		r.Note = *p.Note
	}
	r.UpdatedAt = now.UTC()
	res, err := s.db.ExecContext(ctx, `UPDATE exclusion_rules SET pattern = ?, enabled = ?, note = ?, updated_at = ? WHERE id = ?`,
		r.Pattern, r.Enabled, r.Note, r.UpdatedAt.Format(timeLayout), id)
	if err := requireExclusionRow(res, err, "update exclusion "+id); err != nil {
		return ExclusionRule{}, err
	}
	return r, nil
}

// DeleteExclusion removes the rule with id, or returns ErrExclusionNotFound.
func (s *Store) DeleteExclusion(ctx context.Context, id string) error {
	res, err := s.db.ExecContext(ctx, `DELETE FROM exclusion_rules WHERE id = ?`, id)
	return requireExclusionRow(res, err, "delete exclusion "+id)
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

// PreviewExclusion counts the stored events of the range (scoped to
// instanceID when non-empty) whose field matches pattern, with up to
// ExclusionPreviewSamples matching values and their counts. The match runs in
// SQL (LIKE ... ESCAPE) so events are never loaded.
func (s *Store) PreviewExclusion(ctx context.Context, field, pattern, instanceID, rng string, now time.Time) (ExclusionPreview, error) {
	if err := validateExclusionField(field); err != nil {
		return ExclusionPreview{}, err
	}
	if err := ValidateExclusionPattern(pattern); err != nil {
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
	col := exclusionColumns[field]
	matchWhere := where + ` AND ` + col + ` LIKE ? ESCAPE '\'`
	matchArgs := append(append([]any{}, args...), GlobToLike(pattern))
	matched, err := s.countEvents(ctx, matchWhere, matchArgs)
	if err != nil {
		return ExclusionPreview{}, err
	}
	samples, err := s.topValues(ctx, col, matchWhere, matchArgs, ExclusionPreviewSamples)
	if err != nil {
		return ExclusionPreview{}, err
	}
	return ExclusionPreview{Matched: matched, Total: total, Range: rng, Samples: samples}, nil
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
		list := make([]ExclusionSuggestion, 0, len(vals))
		for _, v := range vals {
			sg := ExclusionSuggestion{Value: v.Value, Count: v.Count}
			for _, r := range rules {
				if r.Field == field && GlobMatch(r.Pattern, v.Value) {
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
