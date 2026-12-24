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
)

// A preview reads the range newest first, one chunk of events at a time, in a
// single grouped pass: the matcher runs once per distinct value of each tested
// field, and the matched values then select the events and the alarm counts.
var (
	// exclusionPreviewBudget is how long a preview keeps reading older chunks.
	exclusionPreviewBudget = 5 * time.Second
	// exclusionPreviewTimeout bounds the first, newest chunk.
	exclusionPreviewTimeout = 20 * time.Second
	// exclusionFirstChunk is the number of events of the first chunk.
	exclusionFirstChunk = 2000
)

const (
	exclusionMaxChunk  = 100_000
	exclusionChunkTime = 400 * time.Millisecond
	// keySeparator joins the action and its raw id; patterns cannot hold it.
	keySeparator = "\x1f"
)

// previewField is one field the rule tests: how events are keyed by it and
// which keys satisfy every condition on it.
type previewField struct {
	name  string
	expr  string
	conds []int // indexes of the rule's conditions
	seen  map[string]*keyMatch
}

type keyMatch struct {
	conds []bool // parallel to previewField.conds
	all   bool
}

type accountCount struct{ total, matched, admin int64 }

// previewCounts is what one chunk, or all chunks so far, add up to.
type previewCounts struct {
	total, matched            int64
	failed, permission, audit int64
	conds                     []int64
	accounts                  map[string]*accountCount
	samples                   map[string]int64
	alarms                    []int64
	events                    []Event
}

func newPreviewCounts(conds, alarms int) *previewCounts {
	return &previewCounts{conds: make([]int64, conds), alarms: make([]int64, alarms),
		accounts: map[string]*accountCount{}, samples: map[string]int64{}}
}

func (c *previewCounts) add(o *previewCounts) {
	c.total, c.matched = c.total+o.total, c.matched+o.matched
	c.failed, c.permission, c.audit = c.failed+o.failed, c.permission+o.permission, c.audit+o.audit
	for i, n := range o.conds {
		c.conds[i] += n
	}
	for i, n := range o.alarms {
		c.alarms[i] += n
	}
	for name, a := range o.accounts {
		if have := c.accounts[name]; have != nil {
			have.total, have.matched, have.admin = have.total+a.total, have.matched+a.matched, have.admin+a.admin
		} else {
			c.accounts[name] = a
		}
	}
	for v, n := range o.samples {
		c.samples[v] += n
	}
	c.events = append(c.events, o.events...)
}

type previewRun struct {
	s          *Store
	rule       ExclusionRule
	instanceID string
	from       string // start of the range
	now        time.Time
	fields     []*previewField
	alarms     []AlarmRule
}

// PreviewExclusion reports what a rule (Field and Pattern, or Conditions)
// would hide among the stored events of the range, scoped to instanceID when
// non-empty. It counts from the newest events backwards: when the budget runs
// out the result is Partial and covers the events since CoveredFrom. If not
// even the newest chunk is counted in time it yields
// ErrExclusionPreviewTooSlow. Cancelling ctx stops the work.
func (s *Store) PreviewExclusion(ctx context.Context, rule ExclusionRule, instanceID, rng string, now time.Time) (ExclusionPreview, error) {
	rule, err := normalizeExclusion(rule)
	if err != nil {
		return ExclusionPreview{}, err
	}
	rng, _, args, err := exclusionWindow(rng, instanceID, now)
	if err != nil {
		return ExclusionPreview{}, err
	}
	run := &previewRun{s: s, rule: rule, instanceID: instanceID, from: args[0].(string), now: now.UTC(), fields: previewFields(rule)}
	if run.alarms, err = s.enabledAlarmRules(ctx); err != nil {
		return ExclusionPreview{}, err
	}

	start := time.Now()
	hard, cancel := context.WithTimeout(ctx, exclusionPreviewTimeout)
	defer cancel()
	budget, stop := context.WithDeadline(hard, start.Add(exclusionPreviewBudget))
	defer stop()

	all := newPreviewCounts(len(rule.Conditions), len(run.alarms))
	covered, partial := "", true
	for hi, size, first := "", exclusionFirstChunk, true; partial; first = false {
		chunkCtx := budget
		if first {
			chunkCtx = hard
		} else if budget.Err() != nil {
			break
		}
		began := time.Now()
		lo, err := run.boundary(chunkCtx, hi, size)
		var part *previewCounts
		if err == nil {
			part, err = run.chunk(chunkCtx, lo, hi, ExclusionPreviewSamples-len(all.events))
		}
		if err != nil {
			// The driver reports an interrupted query in its own words, so the
			// reason is read from the contexts.
			switch {
			case ctx.Err() != nil:
				return ExclusionPreview{}, fmt.Errorf("preview exclusion: %w", ctx.Err())
			case !first && budget.Err() != nil:
			case errors.Is(hard.Err(), context.DeadlineExceeded):
				return ExclusionPreview{}, fmt.Errorf("%w after %s: use a shorter range, one instance or fewer conditions", ErrExclusionPreviewTooSlow, exclusionPreviewTimeout)
			default:
				return ExclusionPreview{}, err
			}
			break
		}
		all.add(part)
		covered, hi, partial = lo, lo, lo != run.from
		size = nextChunk(size, time.Since(began), time.Until(start.Add(exclusionPreviewBudget)))
	}
	return run.result(all, rng, covered, partial)
}

// nextChunk grows or shrinks the chunk towards exclusionChunkTime, and keeps it
// within what is left of the budget.
func nextChunk(size int, took, left time.Duration) int {
	took = max(took, time.Millisecond)
	next := int(float64(size) * float64(min(exclusionChunkTime, max(left, 0))) / float64(took))
	return max(exclusionFirstChunk, min(next, size*4, exclusionMaxChunk))
}

func previewFields(rule ExclusionRule) []*previewField {
	var out []*previewField
	for i, c := range rule.Conditions {
		at := slices.IndexFunc(out, func(f *previewField) bool { return f.name == c.Field })
		if at < 0 {
			at = len(out)
			// The column comes from exclusionColumns, never from user input.
			out = append(out, &previewField{name: c.Field, expr: "COALESCE(" + exclusionColumns[c.Field] + ", '')", seen: map[string]*keyMatch{}})
		}
		out[at].conds = append(out[at].conds, i)
	}
	for _, f := range out {
		if f.name == "action" && slices.ContainsFunc(f.conds, func(i int) bool { return canMatchActionID(rule.Conditions[i].Pattern) }) {
			f.expr = "action || char(31) || COALESCE(" + rawActionID + ", '')"
		}
	}
	return out
}

// match returns how the conditions on f judge an event keyed by key.
func (r *previewRun) match(f *previewField, key string) *keyMatch {
	if m := f.seen[key]; m != nil {
		return m
	}
	value, raw, _ := strings.Cut(key, keySeparator)
	combined := len(r.rule.Conditions) > 1
	m := &keyMatch{conds: make([]bool, len(f.conds)), all: true}
	for n, i := range f.conds {
		c := r.rule.Conditions[i]
		ok := exclusionConditionMatches(c, value, combined)
		if !ok && f.name == "action" {
			ok = exclusionConditionMatches(c, actionID(value, raw), combined)
		}
		m.conds[n], m.all = ok, m.all && ok
	}
	f.seen[key] = m
	return m
}

// scope is the FROM and WHERE of the events in [lo, hi); hi "" is unbounded.
func (r *previewRun) scope(lo, hi string) (string, []any) {
	index, where, args := "idx_audit_events_occurred", "occurred_at >= ?", []any{lo}
	if hi != "" {
		where, args = where+" AND occurred_at < ?", append(args, hi)
	}
	if r.instanceID != "" {
		index, where, args = "idx_audit_events_instance_occurred", where+" AND instance_id = ?", append(args, r.instanceID)
	}
	return " FROM audit_events INDEXED BY " + index + " WHERE " + where, args
}

// boundary is the time of the size-th newest event before hi, or the start of
// the range when fewer are left.
func (r *previewRun) boundary(ctx context.Context, hi string, size int) (string, error) {
	from, args := r.scope(r.from, hi)
	var lo string
	err := r.s.db.QueryRowContext(ctx, `SELECT occurred_at`+from+` ORDER BY occurred_at DESC LIMIT 1 OFFSET ?`,
		append(args, size-1)...).Scan(&lo)
	if errors.Is(err, sql.ErrNoRows) {
		return r.from, nil
	}
	if err != nil {
		return "", fmt.Errorf("find preview chunk: %w", err)
	}
	return lo, nil
}

// chunk counts the events of [lo, hi) and samples up to wantEvents of the
// matched ones.
func (r *previewRun) chunk(ctx context.Context, lo, hi string, wantEvents int) (*previewCounts, error) {
	out := newPreviewCounts(len(r.rule.Conditions), len(r.alarms))
	matched, err := r.group(ctx, lo, hi, out)
	if err != nil || out.matched == 0 {
		return out, err
	}
	// The matched events are those whose every field has a matching key.
	var where []string
	var matchArgs []any
	for i, f := range r.fields {
		list, err := json.Marshal(matched[i])
		if err != nil {
			return nil, fmt.Errorf("encode matched values: %w", err)
		}
		where = append(where, f.expr+" IN (SELECT value FROM json_each(?))")
		matchArgs = append(matchArgs, string(list))
	}
	match := strings.Join(where, " AND ")
	if wantEvents > 0 {
		from, args := r.scope(lo, hi)
		if out.events, err = r.s.exclusionEvents(ctx, `SELECT `+eventColumns+from+` AND `+match+
			` ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`, append(append(args, matchArgs...), wantEvents)); err != nil {
			return nil, err
		}
	}
	return out, r.countAlarms(ctx, lo, hi, match, matchArgs, out)
}

// group reads the chunk grouped by account and tested fields, adds it to out
// and returns, per field, the keys that satisfy the conditions on it.
func (r *previewRun) group(ctx context.Context, lo, hi string, out *previewCounts) ([][]string, error) {
	columns := []string{"principal"}
	for _, f := range r.fields {
		columns = append(columns, f.expr)
	}
	groups := make([]string, len(columns))
	for i := range groups {
		groups[i] = fmt.Sprint(i + 1)
	}
	from, args := r.scope(lo, hi)
	rows, err := r.s.db.QueryContext(ctx, `SELECT `+strings.Join(columns, ", ")+`, COUNT(*),
		SUM(action = 'LOGIN_FAILED' OR (category = 'login' AND success = 0)),
		SUM(category = 'permission'),
		SUM(action LIKE '%AUDIT%' AND action <> 'USER_DEFINED_AUDIT'),
		SUM(`+administrativeEvent+`)`+from+` GROUP BY `+strings.Join(groups, ", "), args...)
	if err != nil {
		return nil, fmt.Errorf("count events: %w", err)
	}
	defer rows.Close()

	var account string
	var n, failed, permission, audit, admin int64
	keys := make([]string, len(r.fields))
	dest := []any{&account}
	for i := range keys {
		dest = append(dest, &keys[i])
	}
	dest = append(dest, &n, &failed, &permission, &audit, &admin)
	matched := make([][]string, len(r.fields))
	listed := make([]map[string]bool, len(r.fields))
	for i := range listed {
		matched[i], listed[i] = []string{}, map[string]bool{}
	}
	for rows.Next() {
		// Matching runs here, where the driver cannot interrupt it.
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		if err := rows.Scan(dest...); err != nil {
			return nil, fmt.Errorf("scan counted events: %w", err)
		}
		all := true
		for i, f := range r.fields {
			m := r.match(f, keys[i])
			for j, c := range f.conds {
				if m.conds[j] {
					out.conds[c] += n
				}
			}
			all = all && m.all
			if m.all && !listed[i][keys[i]] {
				listed[i][keys[i]] = true
				matched[i] = append(matched[i], keys[i])
			}
		}
		out.total += n
		a := out.accounts[account]
		if a == nil {
			a = &accountCount{}
			out.accounts[account] = a
		}
		a.total, a.admin = a.total+n, a.admin+admin
		if !all {
			continue
		}
		a.matched += n
		out.matched += n
		out.failed, out.permission, out.audit = out.failed+failed, out.permission+permission, out.audit+audit
		if len(r.rule.Conditions) == 1 {
			if value, _, _ := strings.Cut(keys[0], keySeparator); value != "" {
				out.samples[value] += n
			}
		}
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate counted events: %w", err)
	}
	return matched, nil
}

func (s *Store) exclusionEvents(ctx context.Context, query string, args []any) ([]Event, error) {
	rows, err := s.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, fmt.Errorf("sample excluded events: %w", err)
	}
	defer rows.Close()
	var out []Event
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

// enabledAlarmRules returns the enabled alarm rules, ready to read their events.
func (s *Store) enabledAlarmRules(ctx context.Context) ([]AlarmRule, error) {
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
	rules = slices.DeleteFunc(rules, func(r AlarmRule) bool { return !r.Enabled })
	for i := range rules {
		rules[i].TimeZone = zone
	}
	return rules, nil
}

// countAlarms counts, per alarm rule, the matched events of the chunk it counts.
func (r *previewRun) countAlarms(ctx context.Context, lo, hi, match string, matchArgs []any, out *previewCounts) error {
	start, err := time.Parse(timeLayout, lo)
	if err != nil {
		return fmt.Errorf("parse preview chunk start: %w", err)
	}
	// The upper bound is exclusive; include an event at now.
	end := r.now.Add(time.Nanosecond)
	if hi != "" {
		if end, err = time.Parse(timeLayout, hi); err != nil {
			return fmt.Errorf("parse preview chunk end: %w", err)
		}
	}
	for i := range r.alarms {
		a := &r.alarms[i]
		if a.FirstSeen != nil && a.history == "" {
			if a.history, err = r.s.firstSeenHistory(ctx, *a); err != nil {
				return fmt.Errorf("alarm rule %s: %w", a.ID, err)
			}
		}
		conds, args, err := r.s.ruleConditions(ctx, *a, start, end)
		if err != nil {
			return fmt.Errorf("alarm rule %s: %w", a.ID, err)
		}
		if r.instanceID != "" {
			conds, args = append(conds, "instance_id = ?"), append(args, r.instanceID)
		}
		if out.alarms[i], err = r.s.countEvents(ctx, strings.Join(conds, " AND ")+" AND "+match, append(args, matchArgs...)); err != nil {
			return fmt.Errorf("alarm rule %s: %w", a.ID, err)
		}
	}
	return nil
}

func (r *previewRun) result(c *previewCounts, rng, covered string, partial bool) (ExclusionPreview, error) {
	from, err := time.Parse(timeLayout, covered)
	if err != nil {
		return ExclusionPreview{}, fmt.Errorf("parse preview coverage: %w", err)
	}
	out := ExclusionPreview{
		Matched: c.matched, Total: c.total, Range: rng, Partial: partial, CoveredFrom: from,
		Samples: []ExclusionSample{}, Events: append([]Event{}, c.events...),
		Warnings: []ExclusionWarning{}, AlarmRules: []ExclusionAlarmRule{},
	}
	for i, cond := range r.rule.Conditions {
		out.Conditions = append(out.Conditions, ExclusionConditionCount{Field: cond.Field, Pattern: cond.Pattern, Matched: c.conds[i]})
	}
	for v, n := range c.samples {
		out.Samples = append(out.Samples, ExclusionSample{Value: v, Count: n})
	}
	slices.SortFunc(out.Samples, func(a, b ExclusionSample) int {
		if a.Count != b.Count {
			return int(b.Count - a.Count)
		}
		return strings.Compare(a.Value, b.Value)
	})
	out.Samples = out.Samples[:min(len(out.Samples), ExclusionPreviewSamples)]
	for _, w := range []ExclusionWarning{
		{Code: ExclusionWarnFailedLogins, Count: c.failed},
		{Code: ExclusionWarnPermissionChanges, Count: c.permission},
		{Code: ExclusionWarnAuditChanges, Count: c.audit},
	} {
		if w.Count > 0 {
			out.Warnings = append(out.Warnings, w)
		}
	}
	admin := ExclusionWarning{Code: ExclusionWarnAdminAccount}
	for name, a := range c.accounts {
		if name != "" && a.matched == a.total && a.admin > 0 {
			admin.Accounts = append(admin.Accounts, name)
			admin.Count += a.total
		}
	}
	if len(admin.Accounts) > 0 {
		slices.Sort(admin.Accounts)
		out.Warnings = append(out.Warnings, admin)
	}
	wide := ExclusionWarning{Code: ExclusionWarnMatchesAnyValue, Count: c.matched}
	for _, cond := range r.rule.Conditions {
		if exclusionMatch(false, cond.Pattern, "") && !slices.Contains(wide.Fields, cond.Field) {
			wide.Fields = append(wide.Fields, cond.Field)
		}
	}
	if len(wide.Fields) > 0 {
		out.Warnings = append(out.Warnings, wide)
	}
	for i, a := range r.alarms {
		if c.alarms[i] > 0 {
			out.AlarmRules = append(out.AlarmRules, ExclusionAlarmRule{ID: a.ID, Name: a.Name, Events: c.alarms[i]})
		}
	}
	return out, nil
}
