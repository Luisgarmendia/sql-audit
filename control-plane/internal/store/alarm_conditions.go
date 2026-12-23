package store

import (
	"context"
	"database/sql/driver"
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"sync"
	"time"

	"modernc.org/sqlite"
)

// maxAfterFailuresSeconds is the longest look-back for earlier failures.
const maxAfterFailuresSeconds = 86400

// AlarmFailures restricts a rule to successful logins that follow at least
// Count failed ones of the same principal and client host in the WindowSeconds
// before, with no successful login in between.
type AlarmFailures struct {
	Count         int `json:"count"`
	WindowSeconds int `json:"window_seconds"`
}

// AlarmSchedule is a weekly schedule; a rule with one counts only the events
// outside it. Days ("mon" to "sun") are the days a period starts on. From and
// To are "HH:MM" wall-clock times, To up to "24:00"; a To before From ends on
// the next day.
type AlarmSchedule struct {
	Days []string `json:"days"`
	From string   `json:"from"`
	To   string   `json:"to"`
}

// WorkingHours is Monday to Friday 08:00-18:00, the default of the offhours
// template and the schedule of the off_hours_permission_change report.
func WorkingHours() AlarmSchedule {
	return AlarmSchedule{Days: []string{"mon", "tue", "wed", "thu", "fri"}, From: "08:00", To: "18:00"}
}

// weekdayNames is indexed by time.Weekday.
var weekdayNames = []string{"sun", "mon", "tue", "wed", "thu", "fri", "sat"}

// weeklyPeriod is a validated AlarmSchedule: a bit per weekday and the minutes
// of the day.
type weeklyPeriod struct {
	days     int64
	from, to int64
}

func (s AlarmSchedule) period() (weeklyPeriod, error) {
	invalid := func(msg string) (weeklyPeriod, error) {
		return weeklyPeriod{}, fmt.Errorf("%w: outside_schedule %s", ErrInvalidAlarmRule, msg)
	}
	var p weeklyPeriod
	for _, d := range s.Days {
		i := slices.Index(weekdayNames, d)
		if i < 0 || p.days&(1<<i) != 0 {
			return invalid("days must be distinct values of mon, tue, wed, thu, fri, sat and sun")
		}
		p.days |= 1 << i
	}
	if p.days == 0 {
		return invalid("days must not be empty")
	}
	minutes := func(v string) (int64, bool) {
		if v == "24:00" {
			return 24 * 60, true
		}
		t, err := time.Parse("15:04", v)
		return int64(t.Hour()*60 + t.Minute()), err == nil && len(v) == 5
	}
	var ok bool
	if p.from, ok = minutes(s.From); !ok || p.from == 24*60 {
		return invalid("from must be HH:MM, 00:00 to 23:59")
	}
	if p.to, ok = minutes(s.To); !ok {
		return invalid("to must be HH:MM, 00:00 to 24:00")
	}
	if p.from == p.to {
		return invalid("from and to must differ")
	}
	return p, nil
}

// outside reports whether the wall-clock time of local is outside the period.
func (p weeklyPeriod) outside(local time.Time) bool {
	m := int64(local.Hour()*60 + local.Minute())
	on := func(d time.Weekday) bool { return p.days&(1<<d) != 0 }
	today := local.Weekday()
	if p.from < p.to {
		return !on(today) || m < p.from || m >= p.to
	}
	return !(on(today) && m >= p.from) && !(on((today+6)%7) && m < p.to)
}

// outsideScheduleFunc is the SQL form of weeklyPeriod.outside:
// (occurred_at, zone name, days, from, to).
const outsideScheduleFunc = "sql_audit_outside_schedule"

// scheduleZones holds the locations named in outsideScheduleFunc calls.
var scheduleZones sync.Map

func init() {
	// A duplicate registration only returns an error; the first one stands.
	_ = sqlite.RegisterDeterministicScalarFunction(outsideScheduleFunc, 5,
		func(_ *sqlite.FunctionContext, args []driver.Value) (driver.Value, error) {
			at, _ := args[0].(string)
			zone, _ := args[1].(string)
			loc, ok := scheduleZones.Load(zone)
			if !ok {
				return nil, fmt.Errorf("unknown schedule zone %q", zone)
			}
			t, err := time.Parse(timeLayout, at)
			if err != nil {
				return nil, fmt.Errorf("parse event time %q: %w", at, err)
			}
			days, _ := args[2].(int64)
			from, _ := args[3].(int64)
			to, _ := args[4].(int64)
			if (weeklyPeriod{days, from, to}).outside(t.In(loc.(*time.Location))) {
				return int64(1), nil
			}
			return int64(0), nil
		})
}

// loginAttemptSQL selects the logins that succeeded or failed. The agent also
// reports logouts in the login category.
const loginAttemptSQL = `category = 'login' AND action NOT IN ('LOGOUT', 'DATABASE_LOGOUT')`

// loginFailures is the one definition of a successful login after failures,
// shared by the brute_force_success report and the alarm rules. It is fed the
// login attempts oldest first.
type loginFailures struct {
	window time.Duration
	byKey  map[string][]time.Time
}

func newLoginFailures(window time.Duration) loginFailures {
	return loginFailures{window: window, byKey: map[string][]time.Time{}}
}

// observe records one attempt and, for a success, returns how many failures of
// the principal and host it follows. A success uses up the failures before it.
func (l loginFailures) observe(principal, host string, at time.Time, success bool) int {
	key := principal + "\x00" + host
	since := at.Add(-l.window)
	kept := l.byKey[key]
	for len(kept) > 0 && kept[0].Before(since) {
		kept = kept[1:]
	}
	if success {
		delete(l.byKey, key)
		return len(kept)
	}
	l.byKey[key] = append(kept, at)
	return 0
}

// successAfterFailuresSQL reads the login attempts of the principals that have
// enough failures in the range; instance is the rule's instance condition.
func successAfterFailuresSQL(instance string) string {
	return `SELECT rowid, occurred_at, principal, COALESCE(client_host, ''), success FROM audit_events
		WHERE occurred_at >= ? AND occurred_at < ? AND +` + loginAttemptSQL + instance + `
		AND lower(principal) IN (SELECT lower(principal) FROM audit_events
			WHERE occurred_at >= ? AND occurred_at < ? AND success = 0 AND ` + loginAttemptSQL + instance + `
			GROUP BY 1 HAVING COUNT(*) >= ?)
		ORDER BY occurred_at, id`
}

// successesAfterFailures returns the rowids of the successful logins in [from, to)
// that meet r.AfterFailures, within the instances of the rule.
func (s *Store) successesAfterFailures(ctx context.Context, r AlarmRule, from, to time.Time) ([]int64, error) {
	window := time.Duration(r.AfterFailures.WindowSeconds) * time.Second
	scope := AlarmFilter{Instance: r.Filter.Instance, InstanceMatch: r.Filter.InstanceMatch}
	scopeConds, scopeArgs := alarmFilterConditions(scope)
	instance := ""
	if len(scopeConds) > 0 {
		instance = " AND " + strings.Join(scopeConds, " AND ")
	}
	// the failures before from count for the successes right after it
	bounds := []any{from.Add(-window).UTC().Format(timeLayout), to.UTC().Format(timeLayout)}
	args := slices.Concat(bounds, scopeArgs, bounds, scopeArgs, []any{r.AfterFailures.Count})
	rows, err := s.db.QueryContext(ctx, successAfterFailuresSQL(instance), args...)
	if err != nil {
		return nil, fmt.Errorf("successes after failures: %w", err)
	}
	defer rows.Close()
	failures := newLoginFailures(window)
	ids := []int64{}
	for rows.Next() {
		var id int64
		var at, principal, host string
		var success bool
		if err := rows.Scan(&id, &at, &principal, &host, &success); err != nil {
			return nil, fmt.Errorf("scan successes after failures: %w", err)
		}
		t, err := parseEventTime(at)
		if err != nil {
			return nil, err
		}
		if failures.observe(principal, host, t, success) >= r.AfterFailures.Count && !t.Before(from) {
			ids = append(ids, id)
		}
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate successes after failures: %w", err)
	}
	return ids, nil
}

// ruleConditions builds the WHERE conditions of the events in [from, to) that
// count for r: its filter plus its conditions. Every query of a rule's events
// goes through it.
func (s *Store) ruleConditions(ctx context.Context, r AlarmRule, from, to time.Time) ([]string, []any, error) {
	conds := []string{"occurred_at >= ?", "occurred_at < ?"}
	args := []any{from.UTC().Format(timeLayout), to.UTC().Format(timeLayout)}
	filterConds, filterArgs := alarmFilterConditions(r.Filter)
	conds = append(conds, filterConds...)
	args = append(args, filterArgs...)
	if r.OutsideSchedule != nil {
		p, err := r.OutsideSchedule.period()
		if err != nil {
			return nil, nil, err
		}
		if r.TimeZone == nil {
			return nil, nil, fmt.Errorf("rule %s: outside_schedule needs a time zone", r.ID)
		}
		scheduleZones.Store(r.TimeZone.String(), r.TimeZone)
		conds = append(conds, outsideScheduleFunc+"(occurred_at, ?, ?, ?, ?) = 1")
		args = append(args, r.TimeZone.String(), p.days, p.from, p.to)
	}
	if r.AfterFailures != nil {
		ids, err := s.successesAfterFailures(ctx, r, from, to)
		if err != nil {
			return nil, nil, err
		}
		list, err := json.Marshal(ids)
		if err != nil {
			return nil, nil, fmt.Errorf("encode event ids: %w", err)
		}
		conds = append(conds, "rowid IN (SELECT value FROM json_each(?))")
		args = append(args, string(list))
	}
	return conds, args, nil
}

func validateRuleConditions(r AlarmRule) error {
	if f := r.AfterFailures; f != nil {
		if f.Count <= 0 {
			return fmt.Errorf("%w: after_failures count must be positive, got %d", ErrInvalidAlarmRule, f.Count)
		}
		if f.WindowSeconds <= 0 || f.WindowSeconds > maxAfterFailuresSeconds {
			return fmt.Errorf("%w: after_failures window_seconds must be 1 to %d, got %d",
				ErrInvalidAlarmRule, maxAfterFailuresSeconds, f.WindowSeconds)
		}
	}
	if r.OutsideSchedule != nil {
		if _, err := r.OutsideSchedule.period(); err != nil {
			return err
		}
	}
	return nil
}

// optionalJSON encodes v for a nullable column: NULL when v is nil.
func optionalJSON[T any](v *T) (any, error) {
	if v == nil {
		return nil, nil
	}
	b, err := json.Marshal(v)
	return string(b), err
}
