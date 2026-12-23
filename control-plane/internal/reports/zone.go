package reports

import (
	"context"
	"log/slog"
	"time"
)

// ZoneStore reads the stored platform time zone name ("" when unset).
type ZoneStore interface {
	LoadTimeZone(ctx context.Context) (string, error)
}

// PlatformLocation is the platform time zone and its name. It reads the store
// on every call, so a change applies at once: callers call it once per request
// or notification, not per rendered time. An unset or invalid stored value
// gives DefaultTimezone (an invalid one is logged); so does a read error, which
// is also returned. The location is never nil.
func PlatformLocation(ctx context.Context, st ZoneStore, log *slog.Logger) (*time.Location, string, error) {
	name, err := st.LoadTimeZone(ctx)
	if err != nil {
		name = ""
	}
	loc, zone, invalid := Location(name)
	if invalid != nil {
		if log == nil {
			log = slog.Default()
		}
		log.WarnContext(ctx, "stored time zone is not valid; using the default", "stored", name, "default", DefaultTimezone)
		loc, zone, _ = Location("")
	}
	return loc, zone, err
}

// OffsetPeriod is the offset a zone has from From until the next period.
type OffsetPeriod struct {
	From          time.Time
	OffsetSeconds int
	Abbreviation  string
}

// offsetStep is how far apart the zone is sampled: shorter than the time
// between two changes of any zone.
const offsetStep = 12 * time.Hour

// OffsetSpan is the span the platform zone periods cover at now: from 2000,
// before any retained data, to the end of the second calendar year after now.
func OffsetSpan(now time.Time) (time.Time, time.Time) {
	return time.Date(2000, 1, 1, 0, 0, 0, 0, time.UTC), time.Date(now.UTC().Year()+3, 1, 1, 0, 0, 0, 0, time.UTC)
}

// OffsetPeriods lists the offsets of loc over [from, to), oldest first; the
// first period starts at from. It samples the zone instead of using
// time.Time.ZoneBounds, which is unreliable past the last listed transition.
func OffsetPeriods(loc *time.Location, from, to time.Time) []OffsetPeriod {
	at := func(t time.Time) OffsetPeriod {
		abbr, offset := t.In(loc).Zone()
		return OffsetPeriod{From: t.UTC(), OffsetSeconds: offset, Abbreviation: abbr}
	}
	same := func(a, b OffsetPeriod) bool {
		return a.OffsetSeconds == b.OffsetSeconds && a.Abbreviation == b.Abbreviation
	}
	out := []OffsetPeriod{at(from)}
	for prev := from; prev.Before(to); prev = prev.Add(offsetStep) {
		last := out[len(out)-1]
		if same(at(prev.Add(offsetStep)), last) {
			continue
		}
		// Changes happen on whole seconds: find the first second that differs.
		low, high := prev, prev.Add(offsetStep)
		for high.Sub(low) > time.Second {
			mid := low.Add(high.Sub(low) / 2).Truncate(time.Second)
			if same(at(mid), last) {
				low = mid
			} else {
				high = mid
			}
		}
		if high.Before(to) {
			out = append(out, at(high))
		}
	}
	return out
}
