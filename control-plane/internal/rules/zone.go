package rules

import "time"

// localTime writes t for a notification text: the platform zone time with the
// zone name and offset, or UTC when the notification has no zone.
func (n Notification) localTime(t time.Time) string {
	if n.Location == nil {
		return t.UTC().Format(time.RFC3339)
	}
	local := t.In(n.Location)
	return local.Format("2006-01-02 15:04:05 ") + n.Location.String() + local.Format(" (UTC-07:00)")
}
