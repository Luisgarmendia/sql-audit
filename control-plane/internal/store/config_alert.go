package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

// configureRe matches sp_configure calls with literal option and numeric value.
// Quoted literals accept doubled single quotes and commas; N'...' and an
// optional EXEC/EXECUTE prefix are accepted. @variable forms are ignored.
var configureRe = regexp.MustCompile(`(?is)\bsp_configure\s+(?:(?:n\s*)?'((?:[^']|'')*)'|(@[A-Za-z0-9_@]+)|([A-Za-z0-9_]+))\s*,\s*(?:(?:n\s*)?'((?:[^']|'')*)'|(@[A-Za-z0-9_@]+)|([-+]?[0-9]+))`)

func parseConfigureStatement(statement *string) (option, value string, ok bool) {
	if statement == nil || *statement == "" {
		return "", "", false
	}
	for _, m := range configureRe.FindAllStringSubmatch(*statement, -1) {
		// Groups: 1 quoted option, 2 @option, 3 bare option,
		// 4 quoted value, 5 @value, 6 numeric value.
		if m[2] != "" || m[5] != "" {
			continue
		}
		opt := m[1]
		if opt != "" {
			opt = strings.ReplaceAll(opt, "''", "'")
		} else {
			opt = m[3]
		}
		if opt == "" || strings.HasPrefix(opt, "@") {
			continue
		}
		rawValue := m[6]
		if rawValue == "" && m[4] != "" {
			rawValue = strings.ReplaceAll(m[4], "''", "'")
		}
		n, err := strconv.ParseInt(rawValue, 10, 64)
		if err != nil {
			continue
		}
		return opt, strconv.FormatInt(n, 10), true
	}
	return "", "", false
}

func eventRawSessionID(raw string) string {
	if strings.TrimSpace(raw) == "" {
		return ""
	}
	dec := json.NewDecoder(strings.NewReader(raw))
	dec.UseNumber()
	var obj map[string]any
	if err := dec.Decode(&obj); err != nil {
		return ""
	}
	v, ok := obj["session_id"]
	if !ok || v == nil {
		return ""
	}
	switch s := v.(type) {
	case string:
		return s
	case json.Number:
		return s.String()
	case float64:
		return strconv.FormatInt(int64(s), 10)
	}
	return ""
}

func sameConfigSession(a, b Event) bool {
	ar, br := eventRawSessionID(a.Raw), eventRawSessionID(b.Raw)
	if ar != "" || br != "" {
		if ar != "" && br != "" {
			return ar == br
		}
		if ar != "" && b.SessionID == ar {
			return true
		}
		if br != "" && a.SessionID == br {
			return true
		}
		return false
	}
	return a.SessionID != "" && a.SessionID == b.SessionID
}

type rowIDScanner struct {
	rows *sql.Rows
	id   *int64
}

func (r rowIDScanner) Scan(dest ...any) error {
	all := make([]any, 0, len(dest)+1)
	all = append(all, r.id)
	all = append(all, dest...)
	return r.rows.Scan(all...)
}

// configIncidentEvents returns the incident's matching events oldest first with
// their audit_events rowids (used as synthesized change ids).
func (s *Store) configIncidentEvents(ctx context.Context, r AlarmRule, inc Incident, now time.Time) ([]Event, []int64, error) {
	from, to := IncidentRange(inc, r, now)
	where, args, err := s.incidentConditions(ctx, IncidentScope{Rule: r, IncidentID: inc.ID,
		GroupKey: inc.GroupKey, From: from, To: to})
	if err != nil {
		return nil, nil, fmt.Errorf("config incident events: %w", err)
	}
	rows, err := s.db.QueryContext(ctx, `SELECT rowid, `+eventColumns+` FROM audit_events `+where+
		` ORDER BY occurred_at, sequence_no`, args...)
	if err != nil {
		return nil, nil, fmt.Errorf("config incident events: %w", err)
	}
	defer rows.Close()
	var events []Event
	var ids []int64
	for rows.Next() {
		var rowid int64
		e, err := scanEvent(rowIDScanner{rows: rows, id: &rowid})
		if err != nil {
			return nil, nil, fmt.Errorf("scan config incident event: %w", err)
		}
		events = append(events, e)
		ids = append(ids, rowid)
	}
	if err := rows.Err(); err != nil {
		return nil, nil, fmt.Errorf("iterate config incident events: %w", err)
	}
	return events, ids, nil
}

// findSpConfigureCompanion looks in the same instance, session and principal
// within two minutes of ev for a dml EXECUTE sys.sp_configure event that names
// the option and value RECONFIGURE applied.
func (s *Store) findSpConfigureCompanion(ctx context.Context, ev Event) (*Event, error) {
	from := ev.OccurredAt.Add(-2 * time.Minute).UTC().Format(timeLayout)
	to := ev.OccurredAt.Add(2 * time.Minute).UTC().Format(timeLayout)
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events
		WHERE instance_id = ? AND occurred_at >= ? AND occurred_at <= ?
			AND category = 'dml' AND action = 'EXECUTE'
			AND (lower(COALESCE(object_name, '')) LIKE '%sp_configure%'
				OR lower(COALESCE(statement, '')) LIKE '%sp_configure%')
			AND id <> ?
		ORDER BY occurred_at DESC, sequence_no DESC LIMIT 200`,
		ev.InstanceID, from, to, ev.ID)
	if err != nil {
		return nil, fmt.Errorf("find sp_configure companion for %s: %w", ev.ID, err)
	}
	defer rows.Close()
	type candidate struct {
		event Event
		diff  time.Duration
	}
	var candidates []candidate
	for rows.Next() {
		c, err := scanEvent(rows)
		if err != nil {
			return nil, fmt.Errorf("scan sp_configure companion for %s: %w", ev.ID, err)
		}
		if !sameConfigSession(ev, c) {
			continue
		}
		if ev.Principal != "" && !strings.EqualFold(c.Principal, ev.Principal) {
			continue
		}
		if _, _, ok := parseConfigureStatement(c.Statement); !ok {
			continue
		}
		diff := c.OccurredAt.Sub(ev.OccurredAt)
		if diff < 0 {
			diff = -diff
		}
		candidates = append(candidates, candidate{event: c, diff: diff})
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate sp_configure companions for %s: %w", ev.ID, err)
	}
	if len(candidates) == 0 {
		return nil, nil
	}
	sort.SliceStable(candidates, func(i, j int) bool {
		if candidates[i].diff != candidates[j].diff {
			return candidates[i].diff < candidates[j].diff
		}
		return candidates[i].event.OccurredAt.Before(candidates[j].event.OccurredAt)
	})
	c := candidates[0].event
	return &c, nil
}

// configBaselineBefore returns the known value before a sp_configure change at
// eventAt. A baseline_changes row up to 15 minutes after the event whose after
// matches the new value wins; otherwise the current baseline item is used only
// when its value differs from the new one. Absent knowledge returns nil, never a
// guessed default. advancedKnown reports whether is_advanced was present.
func (s *Store) configBaselineBefore(ctx context.Context, instanceID, option, newValue string, eventAt time.Time) (*string, bool, bool, error) {
	newNum, err := strconv.ParseInt(newValue, 10, 64)
	if err != nil {
		return nil, false, false, nil
	}
	cutoff := eventAt.Add(15 * time.Minute).UTC().Format(timeLayout)
	rows, err := s.db.QueryContext(ctx, `SELECT before, after FROM baseline_changes
		WHERE instance_id = ? AND section = 'server_config' AND key = ? AND detected_at <= ?
		ORDER BY detected_at DESC, id DESC`, instanceID, option, cutoff)
	if err != nil {
		return nil, false, false, fmt.Errorf("config baseline changes for %s/%s: %w", instanceID, option, err)
	}
	for rows.Next() {
		var before, after sql.NullString
		if err := rows.Scan(&before, &after); err != nil {
			_ = rows.Close()
			return nil, false, false, fmt.Errorf("scan config baseline change: %w", err)
		}
		if !after.Valid {
			continue
		}
		afterObj, ok := parseJSONObject(after.String)
		if !ok {
			continue
		}
		av, ok := objInt(afterObj, "value")
		if !ok || av != newNum {
			continue
		}
		if !before.Valid {
			_ = rows.Close()
			return nil, false, false, nil
		}
		beforeObj, ok := parseJSONObject(before.String)
		if !ok {
			_ = rows.Close()
			return nil, false, false, nil
		}
		bv, ok := objInt(beforeObj, "value")
		if !ok {
			_ = rows.Close()
			return nil, false, false, nil
		}
		b := strconv.FormatInt(bv, 10)
		adv, advKnown := objBool(beforeObj, "is_advanced")
		_ = rows.Close()
		return &b, advKnown, adv, nil
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return nil, false, false, fmt.Errorf("iterate config baseline changes: %w", err)
	}
	if err := rows.Close(); err != nil {
		return nil, false, false, fmt.Errorf("close config baseline changes: %w", err)
	}
	var raw string
	err = s.db.QueryRowContext(ctx, `SELECT value FROM baseline_items
		WHERE instance_id = ? AND section = 'server_config' AND database_name = '' AND key = ?`,
		instanceID, option).Scan(&raw)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, false, false, nil
	}
	if err != nil {
		return nil, false, false, fmt.Errorf("config baseline item for %s/%s: %w", instanceID, option, err)
	}
	obj, ok := parseJSONObject(raw)
	if !ok {
		return nil, false, false, nil
	}
	v, ok := objInt(obj, "value")
	if !ok || v == newNum {
		return nil, false, false, nil
	}
	b := strconv.FormatInt(v, 10)
	adv, advKnown := objBool(obj, "is_advanced")
	return &b, advKnown, adv, nil
}

// ConfigIncidentChanges synthesizes before/after changes for a config alert
// from its matching events (with companion sp_configure lookup) and baseline
// knowledge. When no option can be parsed it returns one clear placeholder
// change with no invented values. It resolves SQLAUDIT_LANG; use
// ConfigIncidentChangesLang to select the language explicitly.
func (s *Store) ConfigIncidentChanges(ctx context.Context, r AlarmRule, inc Incident, now time.Time) ([]BaselineChange, error) {
	return s.ConfigIncidentChangesLang(ctx, i18n.FromEnv(), r, inc, now)
}

// ConfigIncidentChangesLang is ConfigIncidentChanges with operator text in lang.
func (s *Store) ConfigIncidentChangesLang(ctx context.Context, lang i18n.Lang, r AlarmRule, inc Incident, now time.Time) ([]BaselineChange, error) {
	if r.TemplateID != "config" {
		return []BaselineChange{}, nil
	}
	events, ids, err := s.configIncidentEvents(ctx, r, inc, now)
	if err != nil {
		return nil, err
	}
	out := []BaselineChange{}
	for i, ev := range events {
		var companionText string
		option, newValue, ok := parseConfigureStatement(ev.Statement)
		if !ok {
			comp, err := s.findSpConfigureCompanion(ctx, ev)
			if err != nil {
				return nil, err
			}
			if comp != nil {
				option, newValue, ok = parseConfigureStatement(comp.Statement)
				if comp.Statement != nil {
					companionText = *comp.Statement
				}
			}
		}
		if !ok {
			continue
		}
		before, advKnown, adv, err := s.configBaselineBefore(ctx, ev.InstanceID, option, newValue, ev.OccurredAt)
		if err != nil {
			return nil, err
		}
		var rollback *string
		if before != nil && advKnown {
			text := companionText
			if ev.Statement != nil {
				text = *ev.Statement + " " + text
			}
			mentionsAdvanced := strings.Contains(strings.ToLower(text), "advanced") ||
				strings.EqualFold(option, "show advanced options")
			rollback = serverConfigRollback(option, *before, adv || mentionsAdvanced)
		}
		after := newValue
		out = append(out, BaselineChange{
			ID: ids[i], InstanceID: ev.InstanceID, Section: "server_config", DatabaseName: "",
			Key: option, Before: before, After: &after, Rollback: rollback, DetectedAt: ev.OccurredAt,
		})
	}
	if len(out) == 0 && len(events) > 0 {
		last := len(events) - 1
		ev := events[last]
		out = append(out, BaselineChange{
			ID: ids[last], InstanceID: ev.InstanceID, Section: "server_config", DatabaseName: "",
			Key: configPlaceholderKey(lang), DetectedAt: ev.OccurredAt,
		})
	}
	return out, nil
}

// configPlaceholderKey is the key of the synthesized change used when no
// sp_configure option could be parsed.
func configPlaceholderKey(lang i18n.Lang) string {
	return i18n.Pick(lang, "configuración", "configuration")
}

// ConfigChangeLine formats one synthesized config change for notifications. It
// resolves SQLAUDIT_LANG; use ConfigChangeLineLang to select the language
// explicitly.
func ConfigChangeLine(c BaselineChange) string {
	return ConfigChangeLineLang(i18n.FromEnv(), c)
}

// ConfigChangeLineLang is ConfigChangeLine with operator text in lang.
func ConfigChangeLineLang(lang i18n.Lang, c BaselineChange) string {
	if c.Before == nil && c.After == nil && (c.Key == configPlaceholderKey(i18n.ES) || c.Key == configPlaceholderKey(i18n.EN)) {
		return i18n.Pick(lang, "configuración del servidor cambiada (RECONFIGURE)", "server configuration changed (RECONFIGURE)")
	}
	before := i18n.Pick(lang, "antes desconocido", "before unknown")
	if c.Before != nil {
		before = *c.Before
	}
	after := i18n.Pick(lang, "desconocido", "unknown")
	if c.After != nil {
		after = *c.After
	}
	line := fmt.Sprintf("server_config · %s: %s → %s", c.Key, before, after)
	if c.Rollback != nil {
		line += " (" + strings.ReplaceAll(*c.Rollback, "\n", " ") + ")"
	}
	return line
}
