package store

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"
)

const (
	// incidentTopLimit is the number of values each breakdown top lists.
	incidentTopLimit = 5
	// maxIncidentSeriesPoints bounds the per-bucket series of a breakdown.
	maxIncidentSeriesPoints = 240
)

// IncidentScope selects the events of one incident: the rule filter, the
// incident's group values and the half-open range [From, To), exactly the
// conditions CountGroups applies.
type IncidentScope struct {
	Rule AlarmRule
	// IncidentID leaves out the events that its other incidents cover.
	IncidentID string
	GroupKey   string
	From, To   time.Time
}

// IncidentRange returns the range an incident is evaluated over: from
// opened_at minus the rule window to closed_at, or now while it is active.
func IncidentRange(inc Incident, r AlarmRule, now time.Time) (time.Time, time.Time) {
	to := now.UTC()
	if inc.ClosedAt != nil {
		to = inc.ClosedAt.UTC()
	}
	return inc.OpenedAt.UTC().Add(-time.Duration(r.WindowSeconds) * time.Second), to
}

// ParseGroupKey decodes an incident group key into field -> value.
func ParseGroupKey(key string) (map[string]string, error) {
	group := map[string]string{}
	if err := json.Unmarshal([]byte(key), &group); err != nil {
		return nil, fmt.Errorf("parse group key: %w", err)
	}
	return group, nil
}

// incidentConditions builds the WHERE clause. Group values compare against the same
// COALESCE(column, empty) expressions the engine groups by, so an empty value
// matches events without that field.
func (s *Store) incidentConditions(ctx context.Context, sc IncidentScope) (string, []any, error) {
	group, err := ParseGroupKey(sc.GroupKey)
	if err != nil {
		return "", nil, err
	}
	conds, args, err := s.ruleConditions(ctx, sc.Rule, sc.From, sc.To)
	if err != nil {
		return "", nil, err
	}
	if sc.IncidentID != "" {
		conds = append(conds, "NOT "+coveredSQL("i.id <> ?"))
		args = append(args, sc.Rule.ID, sc.IncidentID)
	}
	fields := make([]string, 0, len(group))
	for f := range group {
		if _, ok := groupColumns[f]; !ok {
			return "", nil, fmt.Errorf("group key %s: field %q is not a group_by field", sc.GroupKey, f)
		}
		fields = append(fields, f)
	}
	sort.Strings(fields)
	for _, field := range fields {
		conds = append(conds, sc.Rule.groupValueCond(field))
		args = append(args, group[field])
	}
	return "WHERE " + strings.Join(conds, " AND "), args, nil
}

// IncidentEvents returns the incident's events newest first plus the total
// number of matches ignoring limit and offset. The caller bounds limit.
func (s *Store) IncidentEvents(ctx context.Context, sc IncidentScope, limit, offset int) ([]Event, int, error) {
	where, args, err := s.incidentConditions(ctx, sc)
	if err != nil {
		return nil, 0, fmt.Errorf("incident events: %w", err)
	}
	if sc.Rule.RowsOver != nil {
		matches, err := s.eventsForWhere(ctx, where, args)
		if err != nil {
			return nil, 0, fmt.Errorf("incident events: %w", err)
		}
		view, err := s.relatedViewFromMatches(ctx, matches)
		if err != nil {
			return nil, 0, fmt.Errorf("incident events: %w", err)
		}
		total := len(view)
		if offset >= total {
			return nil, total, nil
		}
		end := total
		if limit > 0 && offset+limit < end {
			end = offset + limit
		}
		return view[offset:end], total, nil
	}
	return s.queryEventPage(ctx, where, args, limit, offset)
}

// ValueCount is a value and how many events carry it.
type ValueCount struct {
	Value string
	Count int
}

// IncidentBreakdown summarizes an incident's events.
type IncidentBreakdown struct {
	Total              int
	DistinctStatements int
	Actions            []ValueCount
	Objects            []ValueCount
	Databases          []ValueCount
	ClientHosts        []ValueCount
	Principals         []ValueCount
	Bucket             time.Duration
	SeriesStart        time.Time
	SeriesCounts       []int
}

// IncidentBreakdown returns the top values per field and the event counts per
// time bucket over [From, To). The bucket is one minute, widened in whole
// minutes so the series never exceeds maxIncidentSeriesPoints points.
func (s *Store) IncidentBreakdown(ctx context.Context, sc IncidentScope) (IncidentBreakdown, error) {
	where, args, err := s.incidentConditions(ctx, sc)
	if err != nil {
		return IncidentBreakdown{}, fmt.Errorf("incident breakdown: %w", err)
	}
	if sc.Rule.RowsOver != nil {
		matches, err := s.eventsForWhere(ctx, where, args)
		if err != nil {
			return IncidentBreakdown{}, fmt.Errorf("incident breakdown: %w", err)
		}
		view, err := s.relatedViewFromMatches(ctx, matches)
		if err != nil {
			return IncidentBreakdown{}, fmt.Errorf("incident breakdown: %w", err)
		}
		return s.breakdownForEvents(ctx, sc, view)
	}
	var b IncidentBreakdown
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM audit_events `+where, args...).Scan(&b.Total); err != nil {
		return IncidentBreakdown{}, fmt.Errorf("incident breakdown total: %w", err)
	}
	if b.DistinctStatements, err = s.incidentDistinctStatements(ctx, where, args); err != nil {
		return IncidentBreakdown{}, err
	}
	for _, t := range []struct {
		column string
		dest   *[]ValueCount
	}{
		{"action", &b.Actions}, {"object_name", &b.Objects}, {"database_name", &b.Databases},
		{"client_host", &b.ClientHosts}, {"principal", &b.Principals},
	} {
		if *t.dest, err = s.incidentTop(ctx, where, args, t.column); err != nil {
			return IncidentBreakdown{}, err
		}
	}
	if err := s.incidentSeries(ctx, sc, where, args, &b); err != nil {
		return IncidentBreakdown{}, err
	}
	return b, nil
}

// IncidentDistinctStatements counts the distinct statements among the
// incident's events, with the same conditions as IncidentEvents. The parts of
// one statement count once: see statementRuns.
func (s *Store) IncidentDistinctStatements(ctx context.Context, sc IncidentScope) (int, error) {
	where, args, err := s.incidentConditions(ctx, sc)
	if err != nil {
		return 0, fmt.Errorf("incident distinct statements: %w", err)
	}
	if sc.Rule.RowsOver != nil {
		matches, err := s.eventsForWhere(ctx, where, args)
		if err != nil {
			return 0, fmt.Errorf("incident distinct statements: %w", err)
		}
		view, err := s.relatedViewFromMatches(ctx, matches)
		if err != nil {
			return 0, fmt.Errorf("incident distinct statements: %w", err)
		}
		return s.distinctStatementsForEvents(ctx, view)
	}
	return s.incidentDistinctStatements(ctx, where, args)
}

// breakdownForEvents summarizes an already-filtered event list (the massread
// access-event view) with the same shape as IncidentBreakdown.
func (s *Store) breakdownForEvents(ctx context.Context, sc IncidentScope, events []Event) (IncidentBreakdown, error) {
	b := IncidentBreakdown{Total: len(events)}
	distinct, err := s.distinctStatementsForEvents(ctx, events)
	if err != nil {
		return IncidentBreakdown{}, err
	}
	b.DistinctStatements = distinct
	tops := func(values func(Event) string) []ValueCount {
		counts := map[string]int{}
		for _, e := range events {
			v := values(e)
			if strings.TrimSpace(v) != "" {
				counts[v]++
			}
		}
		out := make([]ValueCount, 0, len(counts))
		for v, n := range counts {
			out = append(out, ValueCount{Value: v, Count: n})
		}
		sort.Slice(out, func(i, j int) bool {
			if out[i].Count != out[j].Count {
				return out[i].Count > out[j].Count
			}
			return out[i].Value < out[j].Value
		})
		if len(out) > incidentTopLimit {
			out = out[:incidentTopLimit]
		}
		return out
	}
	b.Actions = tops(func(e Event) string { return e.Action })
	b.Objects = tops(func(e Event) string { return derefString(e.ObjectName) })
	b.Databases = tops(func(e Event) string { return derefString(e.DatabaseName) })
	b.ClientHosts = tops(func(e Event) string { return derefString(e.ClientHost) })
	b.Principals = tops(func(e Event) string { return e.Principal })

	start := sc.From.UTC().Truncate(time.Minute)
	span := sc.To.UTC().Sub(start)
	bucket := time.Minute
	if span > maxIncidentSeriesPoints*bucket {
		minutes := (span + maxIncidentSeriesPoints*time.Minute - 1) / (maxIncidentSeriesPoints * time.Minute)
		bucket = minutes * time.Minute
	}
	n := int((span + bucket - 1) / bucket)
	if n < 1 {
		n = 1
	}
	b.Bucket, b.SeriesStart, b.SeriesCounts = bucket, start, make([]int, n)
	for _, e := range events {
		minute := e.OccurredAt.UTC().Truncate(time.Minute)
		idx := int(minute.Sub(start) / bucket)
		if idx < 0 {
			idx = 0
		}
		if idx >= n {
			idx = n - 1
		}
		b.SeriesCounts[idx]++
	}
	return b, nil
}

func (s *Store) incidentDistinctStatements(ctx context.Context, where string, args []any) (int, error) {
	records, err := s.partRecords(ctx, where, args)
	if err != nil {
		return 0, fmt.Errorf("incident distinct statements: %w", err)
	}
	return len(statementRuns(records)), nil
}

// incidentTop lists the most frequent non-empty values of column (an internal
// constant), ties broken by value.
func (s *Store) incidentTop(ctx context.Context, where string, args []any, column string) ([]ValueCount, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT COALESCE(`+column+`, ''), COUNT(*) AS n FROM audit_events `+where+
		` AND TRIM(COALESCE(`+column+`, '')) <> '' GROUP BY 1 ORDER BY n DESC, 1 LIMIT ?`,
		append(append([]any{}, args...), incidentTopLimit)...)
	if err != nil {
		return nil, fmt.Errorf("incident top %s: %w", column, err)
	}
	defer rows.Close()
	out := []ValueCount{}
	for rows.Next() {
		var v ValueCount
		if err := rows.Scan(&v.Value, &v.Count); err != nil {
			return nil, fmt.Errorf("scan incident top %s: %w", column, err)
		}
		out = append(out, v)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate incident top %s: %w", column, err)
	}
	return out, nil
}

// incidentSeries counts events per minute in SQL (the stored text is
// fixed-width, so substr yields the minute) and folds the minutes into buckets.
func (s *Store) incidentSeries(ctx context.Context, sc IncidentScope, where string, args []any, b *IncidentBreakdown) error {
	start := sc.From.UTC().Truncate(time.Minute)
	span := sc.To.UTC().Sub(start)
	bucket := time.Minute
	if span > maxIncidentSeriesPoints*bucket {
		minutes := (span + maxIncidentSeriesPoints*time.Minute - 1) / (maxIncidentSeriesPoints * time.Minute)
		bucket = minutes * time.Minute
	}
	n := int((span + bucket - 1) / bucket)
	if n < 1 {
		n = 1
	}
	b.Bucket, b.SeriesStart, b.SeriesCounts = bucket, start, make([]int, n)
	rows, err := s.db.QueryContext(ctx, `SELECT substr(occurred_at, 1, 16), COUNT(*) FROM audit_events `+where+` GROUP BY 1`, args...)
	if err != nil {
		return fmt.Errorf("incident series: %w", err)
	}
	defer rows.Close()
	for rows.Next() {
		var minute string
		var count int
		if err := rows.Scan(&minute, &count); err != nil {
			return fmt.Errorf("scan incident series: %w", err)
		}
		t, err := time.Parse("2006-01-02T15:04", minute)
		if err != nil {
			return fmt.Errorf("parse incident series minute %q: %w", minute, err)
		}
		idx := int(t.Sub(start) / bucket)
		if idx < 0 {
			idx = 0
		}
		if idx >= n {
			idx = n - 1
		}
		b.SeriesCounts[idx] += count
	}
	if err := rows.Err(); err != nil {
		return fmt.Errorf("iterate incident series: %w", err)
	}
	return nil
}
