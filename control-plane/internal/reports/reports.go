// Package reports holds the request validation and presentation helpers of
// the management reports API. The SQL aggregation lives in the store; this
// package owns the accepted parameters, their exact error messages and the
// comparison arithmetic shared by the report endpoints.
package reports

import (
	"errors"
	"fmt"
	"net/url"
	"sort"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	// MaxRangeDays is the widest report range accepted.
	MaxRangeDays = 366
	// RiskLimit caps the risk rows returned by one query.
	RiskLimit = 500
	// DefaultTimezone is the server-local zone of the off-hours preset when
	// none is configured. When the zone database cannot load it the host zone
	// is used instead.
	DefaultTimezone = "America/Mexico_City"
	// TopLimit caps each top list of a report.
	TopLimit = 10
)

// RiskPresets are the prepared risk queries accepted by /api/reports/risk.
var RiskPresets = []string{
	"brute_force_success",
	"off_hours_permission_change",
	"ddl_by_non_dba",
	"first_access_sensitive",
	"xp_cmdshell_use",
}

// Presets is kept as the short name used by callers and tests.
var Presets = RiskPresets

// Range is a validated report window, half-open [From, To).
type Range struct {
	From time.Time
	To   time.Time
}

// Length is the window duration.
func (r Range) Length() time.Duration { return r.To.Sub(r.From) }

// Previous is the same-length window immediately before From.
func (r Range) Previous() Range { return Range{From: r.From.Add(-r.Length()), To: r.From} }

const dateLayout = "2006-01-02"

// ParseRange validates from and to: both are required, each is RFC3339 or
// YYYY-MM-DD, to is after from and the range is at most MaxRangeDays. A
// date-only from starts at 00:00 UTC; a date-only to covers the whole day, so
// it ends at 00:00 UTC of the next day.
func ParseRange(from, to string) (Range, error) {
	if strings.TrimSpace(from) == "" {
		return Range{}, errors.New("from is required")
	}
	if strings.TrimSpace(to) == "" {
		return Range{}, errors.New("to is required")
	}
	f, err := parseBound(from, false)
	if err != nil {
		return Range{}, fmt.Errorf("from must be RFC3339 or YYYY-MM-DD")
	}
	t, err := parseBound(to, true)
	if err != nil {
		return Range{}, fmt.Errorf("to must be RFC3339 or YYYY-MM-DD")
	}
	if !t.After(f) {
		return Range{}, errors.New("to must be after from")
	}
	if t.Sub(f) > MaxRangeDays*24*time.Hour {
		return Range{}, fmt.Errorf("range must be at most %d days", MaxRangeDays)
	}
	return Range{From: f, To: t}, nil
}

func parseBound(v string, endOfDay bool) (time.Time, error) {
	v = strings.TrimSpace(v)
	if t, err := time.Parse(time.RFC3339, v); err == nil {
		return t.UTC(), nil
	}
	d, err := time.Parse(dateLayout, v)
	if err != nil {
		return time.Time{}, err
	}
	if endOfDay {
		d = d.Add(24 * time.Hour)
	}
	return d, nil
}

// ValidatePrincipal checks a principal filter: a non-empty Noise glob pattern
// (the same syntax and limits as an exclusion rule).
func ValidatePrincipal(pattern string) error {
	pattern = strings.TrimSpace(pattern)
	if pattern == "" {
		return errors.New("principal is required")
	}
	if err := store.ValidateExclusionPattern(pattern); err != nil {
		return fmt.Errorf("principal must be a valid glob pattern")
	}
	return nil
}

// ValidatePreset checks a risk preset name.
func ValidatePreset(p string) error {
	for _, v := range RiskPresets {
		if p == v {
			return nil
		}
	}
	return fmt.Errorf("preset must be one of %s", strings.Join(RiskPresets, ", "))
}

// Location resolves a timezone. Empty means DefaultTimezone; when that zone
// cannot be loaded the host zone is used. It returns the location and its
// canonical name.
func Location(tz string) (*time.Location, string, error) {
	tz = strings.TrimSpace(tz)
	if tz == "" {
		loc, err := time.LoadLocation(DefaultTimezone)
		if err != nil {
			return time.Local, time.Local.String(), nil
		}
		return loc, DefaultTimezone, nil
	}
	loc, err := time.LoadLocation(tz)
	if err != nil {
		return nil, "", errors.New("timezone must be a valid IANA time zone")
	}
	return loc, tz, nil
}

// DBAPrincipals splits a comma-separated DBA allowlist, trimming each entry
// and dropping empties. Order and duplicates are preserved.
func DBAPrincipals(raw string) []string {
	var out []string
	for _, part := range strings.Split(raw, ",") {
		if v := strings.TrimSpace(part); v != "" {
			out = append(out, v)
		}
	}
	return out
}

// RejectUnknown returns an error naming the first query parameter that is not
// in allowed. Parameters are checked in sorted order for a stable message.
func RejectUnknown(q url.Values, allowed ...string) error {
	ok := make(map[string]bool, len(allowed))
	for _, k := range allowed {
		ok[k] = true
	}
	keys := make([]string, 0, len(q))
	for k := range q {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		if !ok[k] {
			return fmt.Errorf("unknown parameter: %s", k)
		}
	}
	return nil
}

// PercentChange is the percentage change from previous to current, or nil when
// previous is zero (an undefined increase).
func PercentChange(previous, current int64) *float64 {
	if previous == 0 {
		return nil
	}
	v := float64(current-previous) / float64(previous) * 100
	return &v
}
