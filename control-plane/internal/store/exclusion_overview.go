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

// ExclusionOverview is the effect of all enabled exclusion rules in scope over
// stored events in a range. Counts are distinct events and rules.
type ExclusionOverview struct {
	Range          string
	ActiveRules    int
	HiddenEvents   int64
	AffectedAlarms int
	Partial        bool
	CoveredFrom    time.Time
}

// overviewEvent is the subset of an audit event the exclusion matcher reads.
type overviewEvent struct {
	instanceID  string
	principal   string
	database    string
	action      string
	object      string
	clientHost  string
	application string
	hostName    string
	rawActionID string
}

func overviewEventMatches(rule ExclusionRule, e overviewEvent) bool {
	conds := rule.AllConditions()
	combined := len(conds) > 1
	for _, c := range conds {
		var value string
		switch c.Field {
		case "principal":
			value = e.principal
		case "database":
			value = e.database
		case "action":
			value = e.action
		case "object":
			value = e.object
		case "client_host":
			value = e.clientHost
		case "application":
			value = e.application
		case "host_name":
			value = e.hostName
		}
		if !exclusionConditionMatches(c, value, combined) {
			if c.Field != "action" || !exclusionConditionMatches(c, actionID(value, e.rawActionID), combined) {
				return false
			}
		}
	}
	return true
}

// overviewRange resolves an overview range to its lower bound text. The all
// range starts at the earliest stored event in scope (or now when empty).
func (s *Store) overviewRange(ctx context.Context, rng, instanceID string, now time.Time) (string, string, error) {
	if rng == "" {
		rng = DashboardRange24h
	}
	switch rng {
	case DashboardRange24h, DashboardRange7d, DashboardRange30d:
		spec := dashboardRanges[rng]
		return rng, now.UTC().Add(-spec.span).Format(timeLayout), nil
	case DashboardRangeAll:
		query, args := `SELECT MIN(occurred_at) FROM audit_events`, []any(nil)
		if instanceID != "" {
			query += ` WHERE instance_id = ?`
			args = append(args, instanceID)
		}
		var earliest sql.NullString
		if err := s.db.QueryRowContext(ctx, query, args...).Scan(&earliest); err != nil {
			return "", "", fmt.Errorf("overview earliest event: %w", err)
		}
		from := now.UTC().Format(timeLayout)
		if earliest.Valid && earliest.String != "" {
			from = earliest.String
		}
		return rng, from, nil
	default:
		return "", "", fmt.Errorf("%w: %q", ErrInvalidDashboardRange, rng)
	}
}

// overviewRules returns enabled exclusions in scope: global plus the requested
// instance, or every enabled rule when no instance is selected.
func (s *Store) overviewRules(ctx context.Context, instanceID string) ([]ExclusionRule, error) {
	if instanceID == "" {
		return s.queryExclusions(ctx, `WHERE enabled = 1`)
	}
	return s.EffectiveExclusions(ctx, instanceID)
}

func overviewBoundary(ctx context.Context, s *Store, from, instanceID, hi string, size int) (string, error) {
	index, where, args := "idx_audit_events_occurred", "occurred_at >= ?", []any{from}
	if hi != "" {
		where, args = where+" AND occurred_at < ?", append(args, hi)
	}
	if instanceID != "" {
		index, where, args = "idx_audit_events_instance_occurred", where+" AND instance_id = ?", append(args, instanceID)
	}
	var lo string
	err := s.db.QueryRowContext(ctx, `SELECT occurred_at FROM audit_events INDEXED BY `+index+` WHERE `+where+
		` ORDER BY occurred_at DESC LIMIT 1 OFFSET ?`, append(args, size-1)...).Scan(&lo)
	if errors.Is(err, sql.ErrNoRows) {
		return from, nil
	}
	if err != nil {
		return "", fmt.Errorf("find overview chunk: %w", err)
	}
	return lo, nil
}

// overviewChunk counts distinct hidden events in [lo, hi) and marks the alarm
// rules that lose at least one of them. affected is updated only on success.
func (s *Store) overviewChunk(ctx context.Context, instanceID, lo, hi string, rules []ExclusionRule,
	alarms []AlarmRule, affected []bool, now time.Time) (int64, error) {
	where, args := "occurred_at >= ?", []any{lo}
	if hi != "" {
		where, args = where+" AND occurred_at < ?", append(args, hi)
	}
	if instanceID != "" {
		where, args = where+" AND instance_id = ?", append(args, instanceID)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT id, instance_id, COALESCE(principal, ''), COALESCE(database_name, ''),
		action, COALESCE(object_name, ''), COALESCE(client_host, ''), COALESCE(application_name, ''),
		COALESCE(host_name, ''), COALESCE(`+rawActionID+`, '') FROM audit_events WHERE `+where, args...)
	if err != nil {
		return 0, fmt.Errorf("scan overview events: %w", err)
	}
	var hidden []string
	for rows.Next() {
		if err := ctx.Err(); err != nil {
			_ = rows.Close()
			return 0, err
		}
		var id string
		var e overviewEvent
		if err := rows.Scan(&id, &e.instanceID, &e.principal, &e.database, &e.action, &e.object,
			&e.clientHost, &e.application, &e.hostName, &e.rawActionID); err != nil {
			_ = rows.Close()
			return 0, fmt.Errorf("scan overview event: %w", err)
		}
		for _, r := range rules {
			if instanceID == "" && r.Scope == ExclusionScopeInstance &&
				(r.InstanceID == nil || *r.InstanceID != e.instanceID) {
				continue
			}
			if overviewEventMatches(r, e) {
				hidden = append(hidden, id)
				break
			}
		}
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return 0, fmt.Errorf("iterate overview events: %w", err)
	}
	if err := rows.Close(); err != nil {
		return 0, fmt.Errorf("close overview events: %w", err)
	}
	if len(hidden) == 0 || len(alarms) == 0 {
		return int64(len(hidden)), nil
	}
	list, err := json.Marshal(hidden)
	if err != nil {
		return 0, fmt.Errorf("encode overview events: %w", err)
	}
	start, err := time.Parse(timeLayout, lo)
	if err != nil {
		return 0, fmt.Errorf("parse overview chunk start: %w", err)
	}
	end := now.UTC().Add(time.Nanosecond)
	if hi != "" {
		if end, err = time.Parse(timeLayout, hi); err != nil {
			return 0, fmt.Errorf("parse overview chunk end: %w", err)
		}
	}
	marked := slices.Clone(affected)
	for i := range alarms {
		if marked[i] {
			continue
		}
		a := &alarms[i]
		if a.FirstSeen != nil && a.history == "" {
			if a.history, err = s.firstSeenHistory(ctx, *a); err != nil {
				return 0, fmt.Errorf("alarm rule %s: %w", a.ID, err)
			}
		}
		conds, condArgs, err := s.ruleConditions(ctx, *a, start, end)
		if err != nil {
			return 0, fmt.Errorf("alarm rule %s: %w", a.ID, err)
		}
		if instanceID != "" {
			conds, condArgs = append(conds, "instance_id = ?"), append(condArgs, instanceID)
		}
		conds, condArgs = append(conds, "id IN (SELECT value FROM json_each(?))"), append(condArgs, string(list))
		n, err := s.countEvents(ctx, strings.Join(conds, " AND "), condArgs)
		if err != nil {
			return 0, fmt.Errorf("alarm rule %s: %w", a.ID, err)
		}
		if n > 0 {
			marked[i] = true
		}
	}
	copy(affected, marked)
	return int64(len(hidden)), nil
}

// ExclusionOverview reports the distinct stored events hidden by any enabled
// exclusion rule in scope, the enabled alarm rules that would lose at least
// one, and the scope's enabled rule count. It reads newest chunks backwards
// under the shared preview budget; on budget exhaustion the counts cover only
// events since CoveredFrom and Partial is true.
func (s *Store) ExclusionOverview(ctx context.Context, instanceID, rng string, now time.Time) (ExclusionOverview, error) {
	rng, from, err := s.overviewRange(ctx, rng, instanceID, now)
	if err != nil {
		return ExclusionOverview{}, err
	}
	rules, err := s.overviewRules(ctx, instanceID)
	if err != nil {
		return ExclusionOverview{}, err
	}
	out := ExclusionOverview{Range: rng, ActiveRules: len(rules)}
	parseCovered := func(text string) error {
		t, err := time.Parse(timeLayout, text)
		if err != nil {
			return fmt.Errorf("parse overview coverage: %w", err)
		}
		out.CoveredFrom = t
		return nil
	}
	if len(rules) == 0 {
		if err := parseCovered(from); err != nil {
			return ExclusionOverview{}, err
		}
		return out, nil
	}
	alarms, err := s.enabledAlarmRules(ctx)
	if err != nil {
		return ExclusionOverview{}, err
	}
	affected := make([]bool, len(alarms))
	start := time.Now()
	hard, cancel := context.WithTimeout(ctx, exclusionPreviewTimeout)
	defer cancel()
	budget, stop := context.WithDeadline(hard, start.Add(exclusionPreviewBudget))
	defer stop()

	covered, partial := from, true
	for hi, size, first := "", exclusionFirstChunk, true; partial; first = false {
		chunkCtx := budget
		if first {
			chunkCtx = hard
		} else if budget.Err() != nil {
			break
		}
		began := time.Now()
		lo, err := overviewBoundary(chunkCtx, s, from, instanceID, hi, size)
		var n int64
		if err == nil {
			n, err = s.overviewChunk(chunkCtx, instanceID, lo, hi, rules, alarms, affected, now)
		}
		if err != nil {
			switch {
			case ctx.Err() != nil:
				return ExclusionOverview{}, fmt.Errorf("exclusions overview: %w", ctx.Err())
			case !first && budget.Err() != nil:
			case errors.Is(hard.Err(), context.DeadlineExceeded):
				return ExclusionOverview{}, fmt.Errorf("%w after %s: use a shorter range, one instance or fewer conditions",
					ErrExclusionPreviewTooSlow, exclusionPreviewTimeout)
			default:
				return ExclusionOverview{}, err
			}
			break
		}
		out.HiddenEvents += n
		covered, hi, partial = lo, lo, lo != from
		size = nextChunk(size, time.Since(began), time.Until(start.Add(exclusionPreviewBudget)))
	}
	out.Partial = partial
	if err := parseCovered(covered); err != nil {
		return ExclusionOverview{}, err
	}
	for _, ok := range affected {
		if ok {
			out.AffectedAlarms++
		}
	}
	return out, nil
}
