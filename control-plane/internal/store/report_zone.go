package store

import "time"

// StartOfDay is the first instant of a local calendar day. Out-of-range days
// are normalised as in time.Date. Where a DST change skips midnight the day
// starts at the change; where it repeats midnight the day starts at the first
// one.
func StartOfDay(year int, month time.Month, day int, loc *time.Location) time.Time {
	year, month, day = time.Date(year, month, day, 12, 0, 0, 0, time.UTC).Date()
	t := time.Date(year, month, day, 0, 0, 0, 0, loc)
	if t.Day() != day {
		_, end := t.ZoneBounds()
		return end
	}
	if begin, _ := t.ZoneBounds(); !begin.IsZero() {
		_, before := begin.Add(-time.Second).Zone()
		_, after := t.Zone()
		earlier := t.Add(time.Duration(after-before) * time.Second)
		if earlier.Before(begin) && earlier.Day() == day {
			return earlier
		}
	}
	return t
}

// localDayBounds is the local day holding t, 23 to 25 hours long around DST changes.
func localDayBounds(t time.Time, loc *time.Location) (time.Time, time.Time) {
	y, m, d := t.In(loc).Date()
	return StartOfDay(y, m, d, loc), StartOfDay(y, m, d+1, loc)
}

// localHourBounds is the local clock hour holding t, cut at any zone change so that
// a repeated hour gives two buckets.
func localHourBounds(t time.Time, loc *time.Location) (time.Time, time.Time) {
	local := t.In(loc)
	start := local.Add(-time.Duration(local.Minute())*time.Minute -
		time.Duration(local.Second())*time.Second - time.Duration(local.Nanosecond()))
	end := start.Add(time.Hour)
	zoneStart, zoneEnd := local.ZoneBounds()
	if !zoneStart.IsZero() && start.Before(zoneStart) {
		start = zoneStart.In(loc)
	}
	if !zoneEnd.IsZero() && end.After(zoneEnd) {
		end = zoneEnd.In(loc)
	}
	return start, end
}

// localSlotStart is where the local clock reads hour on a calendar day; hour may
// lie outside 0-23, as in time.Date. A slot at midnight starts at StartOfDay.
func localSlotStart(year int, month time.Month, day, hour int, loc *time.Location) time.Time {
	wall := time.Date(year, month, day, hour, 0, 0, 0, time.UTC)
	year, month, day = wall.Date()
	if wall.Hour() == 0 {
		return StartOfDay(year, month, day, loc)
	}
	return time.Date(year, month, day, wall.Hour(), 0, 0, 0, loc)
}
