package reports

import (
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// presetDays is how many local days each range preset covers, today included.
var presetDays = map[string]int{"today": 1, "7d": 7, "30d": 30}

// Window is the resolved period of a report request: the reported range, the
// one it is compared with and the zone of buckets and exported dates. Preset is
// empty when the request gave from and to. FirstDay and LastDay are set only
// for a range of local days.
type Window struct {
	Current  Range
	Previous Range
	Location *time.Location
	Zone     string
	Preset   string
	FirstDay string
	LastDay  string
}

// ResolveWindow validates the range, from, to and timezone parameters. A range
// preset runs from local midnight 0, 6 or 29 days ago to now and is compared
// with the same local clock window 1, 7 or 30 days earlier. from and to are
// parsed as in ParseRange and compared with the same length right before from.
// now is read only for a preset.
func ResolveWindow(preset, from, to, timezone string, now func() time.Time) (Window, error) {
	preset = strings.TrimSpace(preset)
	var w Window
	if preset == "" {
		rng, err := ParseRange(from, to)
		if err != nil {
			return Window{}, err
		}
		w.Current, w.Previous = rng, rng.Previous()
	} else if strings.TrimSpace(from) != "" || strings.TrimSpace(to) != "" {
		return Window{}, errors.New("range cannot be combined with from or to")
	} else if presetDays[preset] == 0 {
		return Window{}, errors.New("range must be one of today, 7d, 30d")
	}
	loc, zone, err := Location(timezone)
	if err != nil {
		return Window{}, err
	}
	w.Location, w.Zone, w.Preset = loc, zone, preset
	if preset == "" {
		return w, nil
	}
	days := presetDays[preset]
	end := now().In(loc)
	y, m, d := end.Date()
	first := d - (days - 1)
	w.Current = Range{From: store.StartOfDay(y, m, first, loc).UTC(), To: end.UTC()}
	w.Previous = Range{
		From: store.StartOfDay(y, m, first-days, loc).UTC(),
		To:   time.Date(y, m, d-days, end.Hour(), end.Minute(), end.Second(), end.Nanosecond(), loc).UTC(),
	}
	return w, nil
}

// DayWindow is the period of the local days fromDay to toDay, both included,
// in timezone. It is compared with the same number of local days right before.
func DayWindow(fromDay, toDay, timezone string) (Window, error) {
	first, err := parseDay("from_day", fromDay)
	if err != nil {
		return Window{}, err
	}
	last, err := parseDay("to_day", toDay)
	if err != nil {
		return Window{}, err
	}
	if last.Before(first) {
		return Window{}, errors.New("to_day must not be before from_day")
	}
	// Both are UTC midnights, so every calendar day is 24 hours here.
	days := int(last.Sub(first)/(24*time.Hour)) + 1
	if days > MaxRangeDays {
		return Window{}, fmt.Errorf("range must be at most %d days", MaxRangeDays)
	}
	loc, zone, err := Location(timezone)
	if err != nil {
		return Window{}, err
	}
	y, m, d := first.Date()
	start := store.StartOfDay(y, m, d, loc).UTC()
	return Window{
		Current:  Range{From: start, To: store.StartOfDay(y, m, d+days, loc).UTC()},
		Previous: Range{From: store.StartOfDay(y, m, d-days, loc).UTC(), To: start},
		Location: loc, Zone: zone,
		FirstDay: first.Format(dateLayout), LastDay: last.Format(dateLayout),
	}, nil
}

func parseDay(name, v string) (time.Time, error) {
	v = strings.TrimSpace(v)
	if v == "" {
		return time.Time{}, fmt.Errorf("%s is required", name)
	}
	d, err := time.Parse(dateLayout, v)
	if err != nil {
		return time.Time{}, fmt.Errorf("%s must be YYYY-MM-DD", name)
	}
	return d, nil
}
