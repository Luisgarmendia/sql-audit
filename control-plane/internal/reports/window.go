package reports

import (
	"errors"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// presetDays is how many local days each range preset covers, today included.
var presetDays = map[string]int{"today": 1, "7d": 7, "30d": 30}

// Window is the resolved period of a report request: the reported range, the
// one it is compared with and the zone of buckets and exported dates. Preset is
// empty when the request gave from and to.
type Window struct {
	Current  Range
	Previous Range
	Location *time.Location
	Zone     string
	Preset   string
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
