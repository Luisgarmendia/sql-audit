package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
)

// MaxRuleWindowSeconds is the widest window any rule may have. An event older
// than this is outside every range a rule counts, so its coverage can be
// removed (a legacy rule stored with a wider window keeps its own cutoff).
const MaxRuleWindowSeconds = 7 * 86400

// maxRuleWindowSeconds is the package-local name used by rule validation.
const maxRuleWindowSeconds = MaxRuleWindowSeconds

// asciiLower folds as SQLite's lower() does.
func asciiLower(s string) string {
	return strings.Map(func(c rune) rune {
		if c >= 'A' && c <= 'Z' {
			return c + 'a' - 'A'
		}
		return c
	}, s)
}

// foldsNames reports whether the rule compares principal and client host
// ignoring ASCII case, as SQL Server logins do: rules with after_failures and
// the brute and denied templates, where varying the case would otherwise keep
// an attacker under the threshold. Other rules group them as recorded.
func (r AlarmRule) foldsNames() bool {
	return r.AfterFailures != nil || r.TemplateID == "brute" || r.TemplateID == "denied"
}

func (r AlarmRule) folds(field string) bool {
	return r.foldsNames() && (field == "principal" || field == "client_host")
}

// groupSQL returns what to select and what to group by for the group_by fields.
// A folded field shows one of its spellings.
func (r AlarmRule) groupSQL() (selected, grouped string) {
	keys := alarmGroupColumns(r.GroupBy)
	cols := alarmGroupColumns(r.GroupBy)
	for i, field := range r.GroupBy {
		if r.folds(field) {
			cols[i], keys[i] = "MIN("+keys[i]+")", "lower("+keys[i]+")"
		}
	}
	return strings.Join(cols, ", "), strings.Join(keys, ", ")
}

// groupValueCond holds for the events whose field has the group's value.
func (r AlarmRule) groupValueCond(field string) string {
	col := "COALESCE(" + groupColumns[field] + ", '')"
	if r.folds(field) {
		return "lower(" + col + ") = lower(?)"
	}
	return col + " = ?"
}

// keepIncidentSpelling gives each group of a folding rule the key of its newest
// incident, so that the spelling in the window changing does not start another.
func (s *Store) keepIncidentSpelling(ctx context.Context, r AlarmRule, groups []GroupCount) error {
	if !r.foldsNames() {
		return nil
	}
	for i := range groups {
		var key string
		err := s.db.QueryRowContext(ctx, `SELECT group_key FROM alarm_incidents
			WHERE rule_id = ? AND lower(group_key) = lower(?) ORDER BY opened_at DESC, id LIMIT 1`,
			r.ID, groups[i].Key).Scan(&key)
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			return fmt.Errorf("incident spelling of rule %s: %w", r.ID, err)
		}
		groups[i].Key = key
	}
	return nil
}

// CoverageCursor is where the next cleanup step of the covered events starts.
type CoverageCursor struct{ IncidentID, EventID string }

// The settings rows that persist covered-event cleanup progress across
// restarts: the next cleanup cursor and the latest evaluation time seen (the
// monotonic coverage watermark).
const (
	coverageCursorKey    = "rules.coverage_prune_cursor"
	coverageWatermarkKey = "rules.coverage_watermark"
)

// LoadCoverageCursor returns the persisted covered-event cleanup cursor, the
// zero cursor when none was saved.
func (s *Store) LoadCoverageCursor(ctx context.Context) (CoverageCursor, error) {
	var raw string
	err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, coverageCursorKey).Scan(&raw)
	if errors.Is(err, sql.ErrNoRows) {
		return CoverageCursor{}, nil
	}
	if err != nil {
		return CoverageCursor{}, fmt.Errorf("read coverage cursor: %w", err)
	}
	var cursor CoverageCursor
	if raw != "" {
		if err := json.Unmarshal([]byte(raw), &cursor); err != nil {
			return CoverageCursor{}, fmt.Errorf("decode coverage cursor: %w", err)
		}
	}
	return cursor, nil
}

// SaveCoverageCursor persists the next covered-event cleanup position.
func (s *Store) SaveCoverageCursor(ctx context.Context, cursor CoverageCursor) error {
	raw, err := json.Marshal(cursor)
	if err != nil {
		return fmt.Errorf("encode coverage cursor: %w", err)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, coverageCursorKey, string(raw)); err != nil {
		return fmt.Errorf("write coverage cursor: %w", err)
	}
	return nil
}

// AdvanceCoverageWatermark returns max(now, persisted watermark) and stores now
// when it is later. The watermark only moves forward, so a clock moved backwards
// never lowers the time coverage retention and rule evaluation use.
func (s *Store) AdvanceCoverageWatermark(ctx context.Context, now time.Time) (time.Time, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return time.Time{}, fmt.Errorf("advance coverage watermark: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	var raw string
	err = tx.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, coverageWatermarkKey).Scan(&raw)
	var watermark time.Time
	switch {
	case errors.Is(err, sql.ErrNoRows):
	case err != nil:
		return time.Time{}, fmt.Errorf("read coverage watermark: %w", err)
	case raw != "":
		if watermark, err = time.Parse(timeLayout, raw); err != nil {
			return time.Time{}, fmt.Errorf("parse coverage watermark: %w", err)
		}
	}
	now = now.UTC()
	if !now.After(watermark) {
		if err := tx.Commit(); err != nil {
			return time.Time{}, fmt.Errorf("advance coverage watermark: %w", err)
		}
		return watermark, nil
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`,
		coverageWatermarkKey, now.Format(timeLayout)); err != nil {
		return time.Time{}, fmt.Errorf("write coverage watermark: %w", err)
	}
	if err := tx.Commit(); err != nil {
		return time.Time{}, fmt.Errorf("advance coverage watermark: %w", err)
	}
	return now, nil
}

// PruneCoveredEvents looks at the next limit rows of coverage after after and,
// in one short write, removes those that can no longer matter: the event is
// gone, or it is older than any window and no other incident of the group spans
// it (that incident would list it again). It returns where to go on, the zero
// cursor once it reached the end.
func (s *Store) PruneCoveredEvents(ctx context.Context, after CoverageCursor, limit int, now time.Time) (CoverageCursor, error) {
	var next CoverageCursor
	err := s.db.QueryRowContext(ctx, `SELECT incident_id, event_id FROM alarm_incident_events
		WHERE (incident_id, event_id) > (?, ?) ORDER BY incident_id, event_id LIMIT 1 OFFSET ?`,
		after.IncidentID, after.EventID, limit-1).Scan(&next.IncidentID, &next.EventID)
	bound, args := "", []any{after.IncidentID, after.EventID}
	switch {
	case errors.Is(err, sql.ErrNoRows):
		next = CoverageCursor{}
	case err != nil:
		return after, fmt.Errorf("prune covered events: %w", err)
	default:
		bound = " AND (c.incident_id, c.event_id) <= (?, ?)"
		args = append(args, next.IncidentID, next.EventID)
	}
	nowText := now.UTC().Format(timeLayout)
	if _, err := s.db.ExecContext(ctx, `DELETE FROM alarm_incident_events AS c
		WHERE (c.incident_id, c.event_id) > (?, ?)`+bound+` AND (
			NOT EXISTS (SELECT 1 FROM audit_events e WHERE e.id = c.event_id)
			OR EXISTS (SELECT 1 FROM audit_events e
				JOIN alarm_incidents own ON own.id = c.incident_id
				JOIN alarm_rules r ON r.id = own.rule_id
				WHERE e.id = c.event_id
					AND substr(e.occurred_at, 1, 19) < strftime('%Y-%m-%dT%H:%M:%S', substr(?, 1, 19),
						'-' || max(r.window_seconds, ?) || ' seconds')
					AND NOT EXISTS (SELECT 1 FROM alarm_incidents o
						WHERE o.rule_id = own.rule_id AND o.group_key = own.group_key AND o.id <> own.id
							AND substr(e.occurred_at, 1, 19) >= strftime('%Y-%m-%dT%H:%M:%S', substr(o.opened_at, 1, 19),
								'-' || r.window_seconds || ' seconds')
							AND (o.closed_at IS NULL OR e.occurred_at < o.closed_at))))`,
		append(args, nowText, maxRuleWindowSeconds)...); err != nil {
		return after, fmt.Errorf("prune covered events: %w", err)
	}
	return next, nil
}
