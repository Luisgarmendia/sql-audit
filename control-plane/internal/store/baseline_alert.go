package store

import (
	"context"
	"database/sql"
	"fmt"
	"time"
)

// baselineNotResolvedCond excludes changes already covered by a resolved
// incident of the rule. Like notResolvedConds for events, a covered change
// never counts again after resolution.
const baselineNotResolvedCond = `NOT EXISTS (
	SELECT 1 FROM alarm_incident_changes c
	JOIN alarm_incidents i ON i.id = c.incident_id
	WHERE c.change_id = baseline_changes.id AND i.rule_id = ? AND i.status = ?)`

func baselineGroupValues(r AlarmRule, instanceID string) []string {
	vals := make([]string, len(r.GroupBy))
	for i, field := range r.GroupBy {
		if field == "instance_id" {
			vals[i] = instanceID
		}
	}
	return vals
}

// CountBaselineGroups counts the uncovered baseline changes of r in [from, to)
// grouped by instance, keeping groups with at least minCount changes.
func (s *Store) CountBaselineGroups(ctx context.Context, r AlarmRule, from, to time.Time, minCount int) ([]GroupCount, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, COUNT(*), MAX(detected_at)
		FROM baseline_changes
		WHERE detected_at >= ? AND detected_at < ? AND `+baselineNotResolvedCond+`
		GROUP BY instance_id HAVING COUNT(*) >= ? ORDER BY instance_id`,
		from.UTC().Format(timeLayout), to.UTC().Format(timeLayout), r.ID, IncidentResolved, minCount)
	if err != nil {
		return nil, fmt.Errorf("count baseline groups of rule %s: %w", r.ID, err)
	}
	defer rows.Close()
	var out []GroupCount
	for rows.Next() {
		var g GroupCount
		var instance, last string
		if err := rows.Scan(&instance, &g.Count, &last); err != nil {
			return nil, fmt.Errorf("scan baseline group of rule %s: %w", r.ID, err)
		}
		if g.LastEventAt, err = time.Parse(timeLayout, last); err != nil {
			return nil, fmt.Errorf("parse baseline group last event of rule %s: %w", r.ID, err)
		}
		if g.Key, err = GroupKey(r.GroupBy, baselineGroupValues(r, instance)); err != nil {
			return nil, err
		}
		out = append(out, g)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate baseline groups of rule %s: %w", r.ID, err)
	}
	return out, nil
}

// CoverBaselineIncident marks the changes of the group in [from, to) that no
// resolved incident covers as covered by incidentID.
func (s *Store) CoverBaselineIncident(ctx context.Context, r AlarmRule, incidentID, groupKey string, from, to time.Time) error {
	group, err := ParseGroupKey(groupKey)
	if err != nil {
		return fmt.Errorf("cover baseline incident %s: %w", incidentID, err)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT OR IGNORE INTO alarm_incident_changes (incident_id, change_id)
		SELECT ?, id FROM baseline_changes
		WHERE detected_at >= ? AND detected_at < ? AND instance_id = ? AND `+baselineNotResolvedCond,
		incidentID, from.UTC().Format(timeLayout), to.UTC().Format(timeLayout), group["instance_id"], r.ID, IncidentResolved); err != nil {
		return fmt.Errorf("cover baseline incident %s: %w", incidentID, err)
	}
	return nil
}

// BaselineIncidentChanges lists the baseline changes covered by incidentID,
// oldest first.
func (s *Store) BaselineIncidentChanges(ctx context.Context, incidentID string) ([]BaselineChange, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT b.id, b.instance_id, b.section, b.database_name, b.key,
		b.before, b.after, b.detected_at
		FROM alarm_incident_changes c JOIN baseline_changes b ON b.id = c.change_id
		WHERE c.incident_id = ? ORDER BY b.detected_at, b.id`, incidentID)
	if err != nil {
		return nil, fmt.Errorf("list changes of incident %s: %w", incidentID, err)
	}
	defer rows.Close()
	out := []BaselineChange{}
	for rows.Next() {
		var c BaselineChange
		var before, after sql.NullString
		var detected string
		if err := rows.Scan(&c.ID, &c.InstanceID, &c.Section, &c.DatabaseName, &c.Key,
			&before, &after, &detected); err != nil {
			return nil, fmt.Errorf("scan change of incident %s: %w", incidentID, err)
		}
		if before.Valid {
			v := before.String
			c.Before = &v
		}
		if after.Valid {
			v := after.String
			c.After = &v
		}
		if c.DetectedAt, err = time.Parse(timeLayout, detected); err != nil {
			return nil, fmt.Errorf("parse change detected_at of incident %s: %w", incidentID, err)
		}
		out = append(out, c)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate changes of incident %s: %w", incidentID, err)
	}
	return out, nil
}

// BaselineIncidentChangeCount returns how many changes incidentID covers.
func (s *Store) BaselineIncidentChangeCount(ctx context.Context, incidentID string) (int, error) {
	var n int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM alarm_incident_changes
		WHERE incident_id = ?`, incidentID).Scan(&n); err != nil {
		return 0, fmt.Errorf("count changes of incident %s: %w", incidentID, err)
	}
	return n, nil
}

// previewBaselineRule counts baseline changes in the range and groups the
// rule window by instance, ignoring incidents like every preview.
func (s *Store) previewBaselineRule(ctx context.Context, r AlarmRule, rng string, now time.Time) (AlarmPreview, error) {
	if rng == "" {
		rng = "24h"
	}
	to := now.UTC()
	from := to
	if rng == "all" {
		var earliest sql.NullString
		if err := s.db.QueryRowContext(ctx, `SELECT MIN(detected_at) FROM baseline_changes`).Scan(&earliest); err != nil {
			return AlarmPreview{}, fmt.Errorf("preview baseline earliest change: %w", err)
		}
		if earliest.Valid && earliest.String != "" {
			t, err := time.Parse(timeLayout, earliest.String)
			if err != nil {
				return AlarmPreview{}, fmt.Errorf("parse preview baseline earliest change: %w", err)
			}
			if t.Before(to) {
				from = t.UTC()
			}
		}
	} else {
		span, ok := alarmPreviewRanges[rng]
		if !ok {
			return AlarmPreview{}, fmt.Errorf("preview alarm rule range %q: %w", rng, ErrInvalidAlarmRange)
		}
		from = to.Add(-span)
	}
	var total, matched int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM baseline_changes
		WHERE detected_at >= ? AND detected_at < ?`,
		from.UTC().Format(timeLayout), to.UTC().Format(timeLayout)).Scan(&total); err != nil {
		return AlarmPreview{}, fmt.Errorf("preview baseline total: %w", err)
	}
	matched = total
	window := time.Duration(r.WindowSeconds) * time.Second
	windowFrom := to.Add(-window)
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, COUNT(*), MAX(detected_at)
		FROM baseline_changes WHERE detected_at >= ? AND detected_at < ?
		GROUP BY instance_id ORDER BY COUNT(*) DESC, instance_id LIMIT ?`,
		windowFrom.UTC().Format(timeLayout), to.UTC().Format(timeLayout), alarmPreviewGroupLimit)
	if err != nil {
		return AlarmPreview{}, fmt.Errorf("preview baseline groups: %w", err)
	}
	defer rows.Close()
	groups := []AlarmPreviewGroup{}
	for rows.Next() {
		var instance, last string
		var g AlarmPreviewGroup
		if err := rows.Scan(&instance, &g.Count, &last); err != nil {
			return AlarmPreview{}, fmt.Errorf("scan preview baseline group: %w", err)
		}
		if g.LastAt, err = time.Parse(timeLayout, last); err != nil {
			return AlarmPreview{}, fmt.Errorf("parse preview baseline last_at: %w", err)
		}
		if g.Key, err = GroupKey(r.GroupBy, baselineGroupValues(r, instance)); err != nil {
			return AlarmPreview{}, err
		}
		g.Breaching = g.Count >= r.Threshold
		groups = append(groups, g)
	}
	if err := rows.Err(); err != nil {
		return AlarmPreview{}, fmt.Errorf("iterate preview baseline groups: %w", err)
	}
	var breaching int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM (
		SELECT instance_id FROM baseline_changes WHERE detected_at >= ? AND detected_at < ?
		GROUP BY instance_id HAVING COUNT(*) >= ?) AS breaching_groups`,
		windowFrom.UTC().Format(timeLayout), to.UTC().Format(timeLayout), r.Threshold).Scan(&breaching); err != nil {
		return AlarmPreview{}, fmt.Errorf("preview baseline breaching groups: %w", err)
	}
	return AlarmPreview{From: from, To: to, Matched: matched, Total: total,
		Groups: groups, BreachingGroups: breaching, Sample: []Event{}}, nil
}
