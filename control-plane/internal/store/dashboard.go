package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// Dashboard range identifiers accepted by DashboardParams.Range.
const (
	DashboardRange24h = "24h"
	DashboardRange7d  = "7d"
	DashboardRange30d = "30d"
	DashboardRangeAll = "all"
)

// DashboardTopLimit caps each top list; DashboardRecentLimit caps recent
// changes and DashboardIncidentLimit caps the latest incidents.
const (
	DashboardTopLimit      = 10
	DashboardRecentLimit   = 10
	DashboardIncidentLimit = 5
)

// ErrInvalidDashboardRange is returned for a range other than 24h, 7d, 30d or all.
var ErrInvalidDashboardRange = errors.New("invalid dashboard range")

// dashboardCategories are the categories reported in by_category and series.
var dashboardCategories = []string{"login", "ddl", "dml", "permission", "admin"}

type dashboardRangeSpec struct {
	span   time.Duration
	bucket time.Duration
}

var dashboardRanges = map[string]dashboardRangeSpec{
	DashboardRange24h: {24 * time.Hour, time.Hour},
	DashboardRange7d:  {7 * 24 * time.Hour, 6 * time.Hour},
	DashboardRange30d: {30 * 24 * time.Hour, 24 * time.Hour},
}

// dashboardAllMaxBuckets caps the series returned for the all range.
const dashboardAllMaxBuckets = 200

// ValidDashboardRange reports whether r is an accepted range identifier.
func ValidDashboardRange(r string) bool {
	if r == DashboardRangeAll {
		return true
	}
	_, ok := dashboardRanges[r]
	return ok
}

// DashboardParams selects the dashboard window. InstanceID "" covers all
// instances; OnlineWindow is how recently an agent must have reported to
// count as online.
type DashboardParams struct {
	Range        string
	InstanceID   string
	Now          time.Time
	OnlineWindow time.Duration
}

// DashboardTotals are the headline counts of the range.
type DashboardTotals struct {
	Events       int64
	Failed       int64
	FailedLogins int64
	DDL          int64
	Permission   int64
}

// DashboardPoint is one zero-filled time bucket.
type DashboardPoint struct {
	Start      time.Time
	Categories map[string]int64
	Failed     int64
}

// TopCount is one entry of a top-failed list; Key is the principal or client host.
type TopCount struct {
	Key    string
	Count  int64
	LastAt time.Time
}

// FleetItem is one instance in the fleet summary.
type FleetItem struct {
	ID              string
	Name            string
	AgentOnline     bool
	AgentLastSeenAt time.Time // zero when the instance has no agent
	LastEventAt     time.Time // zero when the instance has no events
	EventsInRange   int64
}

// DashboardFleet summarizes instances and agents. It is never instance-scoped.
type DashboardFleet struct {
	Instances             int
	AgentsOnline          int
	AgentsOffline         int
	InstancesWithoutAgent int
	Items                 []FleetItem
}

// DashboardIncidents counts active incidents and lists the newest ones.
type DashboardIncidents struct {
	Open   int
	Ack    int
	Latest []Incident
}

// Dashboard is the aggregated management view for one range.
type Dashboard struct {
	From                time.Time
	To                  time.Time
	BucketSeconds       int
	Totals              DashboardTotals
	ByCategory          map[string]int64
	Series              []DashboardPoint
	TopFailedPrincipals []TopCount
	TopFailedHosts      []TopCount
	RecentChanges       []Event
	Fleet               DashboardFleet
	Incidents           DashboardIncidents
}

// Dashboard aggregates events, fleet and incidents for the management view.
// The window is [From, To) with To = Now truncated to the bucket size plus one
// bucket for fixed ranges; the all range spans from the earliest matching
// event's UTC day to the end of the current UTC day. Series holds every bucket
// in ascending order, zero-filled. Events are aggregated in SQL, never loaded
// wholesale.
func (s *Store) Dashboard(ctx context.Context, p DashboardParams) (Dashboard, error) {
	if !ValidDashboardRange(p.Range) {
		return Dashboard{}, fmt.Errorf("dashboard range %q: %w", p.Range, ErrInvalidDashboardRange)
	}
	now := p.Now.UTC()
	var from, to time.Time
	var bucket time.Duration
	if p.Range == DashboardRangeAll {
		var err error
		from, to, bucket, err = s.dashboardAllWindow(ctx, p.InstanceID, now)
		if err != nil {
			return Dashboard{}, err
		}
	} else {
		spec := dashboardRanges[p.Range]
		bucket = spec.bucket
		to = now.Truncate(bucket).Add(bucket)
		from = to.Add(-spec.span)
	}
	d := Dashboard{
		From: from, To: to, BucketSeconds: int(bucket / time.Second),
		ByCategory: make(map[string]int64, len(dashboardCategories)),
	}
	for _, c := range dashboardCategories {
		d.ByCategory[c] = 0
	}
	n := int((to.Sub(from) + bucket - 1) / bucket)
	if n > dashboardAllMaxBuckets {
		n = dashboardAllMaxBuckets
	}
	if n < 1 {
		n = 1
	}
	d.Series = make([]DashboardPoint, n)
	for i := range d.Series {
		pt := DashboardPoint{Start: from.Add(time.Duration(i) * bucket), Categories: make(map[string]int64, len(dashboardCategories))}
		for _, c := range dashboardCategories {
			pt.Categories[c] = 0
		}
		d.Series[i] = pt
	}
	scope := EventFilter{InstanceID: p.InstanceID, From: from, To: to}
	if err := s.dashboardSeries(ctx, &d, scope, bucket); err != nil {
		return Dashboard{}, err
	}
	var err error
	if d.TopFailedPrincipals, err = s.topFailed(ctx, scope, "principal"); err != nil {
		return Dashboard{}, err
	}
	if d.TopFailedHosts, err = s.topFailed(ctx, scope, "client_host"); err != nil {
		return Dashboard{}, err
	}
	if d.RecentChanges, err = s.recentChanges(ctx, scope); err != nil {
		return Dashboard{}, err
	}
	if d.Fleet, err = s.dashboardFleet(ctx, from, to, now, p.OnlineWindow); err != nil {
		return Dashboard{}, err
	}
	if d.Incidents, err = s.dashboardIncidents(ctx); err != nil {
		return Dashboard{}, err
	}
	return d, nil
}

// dashboardAllWindow resolves the all range: from the UTC midnight of the
// earliest matching event (or today when there are none) to the end of the
// current UTC day, with a whole-day bucket sized to cap the series near 200
// points.
func (s *Store) dashboardAllWindow(ctx context.Context, instanceID string, now time.Time) (time.Time, time.Time, time.Duration, error) {
	where, args := eventConditions(EventFilter{InstanceID: instanceID}, true)
	var minAt sql.NullString
	if err := s.db.QueryRowContext(ctx, "SELECT MIN(occurred_at) FROM audit_events "+where, args...).Scan(&minAt); err != nil {
		return time.Time{}, time.Time{}, 0, fmt.Errorf("dashboard earliest event: %w", err)
	}
	earliest := now
	if minAt.Valid && minAt.String != "" {
		t, err := time.Parse(timeLayout, minAt.String)
		if err != nil {
			return time.Time{}, time.Time{}, 0, fmt.Errorf("parse dashboard earliest occurred_at: %w", err)
		}
		earliest = t.UTC()
		if earliest.After(now) {
			earliest = now
		}
	}
	to := now.Truncate(24 * time.Hour).Add(24 * time.Hour)
	from := earliest.Truncate(24 * time.Hour)
	bucketDays := 1
	if span := now.Sub(earliest); span > 0 {
		const target = dashboardAllMaxBuckets * 24 * time.Hour
		bucketDays = int((span + target - 1) / target)
		if bucketDays < 1 {
			bucketDays = 1
		}
	}
	return from, to, time.Duration(bucketDays) * 24 * time.Hour, nil
}

// dashboardSeries groups events by hour, category and outcome in SQL (the
// stored text is fixed-width, so substr yields the hour) and folds the hourly
// groups into the range's buckets in Go.
func (s *Store) dashboardSeries(ctx context.Context, d *Dashboard, scope EventFilter, bucket time.Duration) error {
	where, args := eventConditions(scope, true)
	rows, err := s.db.QueryContext(ctx, `SELECT substr(occurred_at, 1, 13), category, success, COUNT(*)
		FROM audit_events `+where+` GROUP BY 1, 2, 3`, args...)
	if err != nil {
		return fmt.Errorf("dashboard series: %w", err)
	}
	defer rows.Close()
	for rows.Next() {
		var hour, category string
		var success bool
		var count int64
		if err := rows.Scan(&hour, &category, &success, &count); err != nil {
			return fmt.Errorf("scan dashboard series: %w", err)
		}
		t, err := time.Parse("2006-01-02T15", hour)
		if err != nil {
			return fmt.Errorf("parse dashboard hour %q: %w", hour, err)
		}
		idx := int(t.Sub(d.From) / bucket)
		if idx < 0 || len(d.Series) == 0 {
			continue
		}
		if idx >= len(d.Series) {
			idx = len(d.Series) - 1
		}
		pt := &d.Series[idx]
		d.Totals.Events += count
		if _, known := pt.Categories[category]; known {
			pt.Categories[category] += count
			d.ByCategory[category] += count
		}
		if !success {
			pt.Failed += count
			d.Totals.Failed += count
			if category == "login" {
				d.Totals.FailedLogins += count
			}
		}
		switch category {
		case "ddl":
			d.Totals.DDL += count
		case "permission":
			d.Totals.Permission += count
		}
	}
	if err := rows.Err(); err != nil {
		return fmt.Errorf("iterate dashboard series: %w", err)
	}
	return nil
}

// topFailed lists the most frequent values of column (an internal constant)
// among failed events, ties broken by key.
func (s *Store) topFailed(ctx context.Context, scope EventFilter, column string) ([]TopCount, error) {
	where, args := eventConditions(scope, true)
	where += " AND success = 0 AND " + column + " IS NOT NULL AND " + column + " <> ''"
	rows, err := s.db.QueryContext(ctx, "SELECT "+column+", COUNT(*) AS n, MAX(occurred_at) FROM audit_events "+where+
		" GROUP BY "+column+" ORDER BY n DESC, "+column+" LIMIT ?", append(args, DashboardTopLimit)...)
	if err != nil {
		return nil, fmt.Errorf("top failed %s: %w", column, err)
	}
	defer rows.Close()
	out := []TopCount{}
	for rows.Next() {
		var c TopCount
		var last string
		if err := rows.Scan(&c.Key, &c.Count, &last); err != nil {
			return nil, fmt.Errorf("scan top failed %s: %w", column, err)
		}
		if c.LastAt, err = time.Parse(timeLayout, last); err != nil {
			return nil, fmt.Errorf("parse top failed %s last_at: %w", column, err)
		}
		out = append(out, c)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate top failed %s: %w", column, err)
	}
	return out, nil
}

func (s *Store) recentChanges(ctx context.Context, scope EventFilter) ([]Event, error) {
	where, args := eventConditions(scope, true)
	rows, err := s.db.QueryContext(ctx, "SELECT "+eventColumns+" FROM audit_events "+where+
		" AND category IN ('ddl', 'permission') ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?",
		append(args, DashboardRecentLimit)...)
	if err != nil {
		return nil, fmt.Errorf("dashboard recent changes: %w", err)
	}
	defer rows.Close()
	out := []Event{}
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, fmt.Errorf("scan recent change: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate recent changes: %w", err)
	}
	return out, nil
}

func (s *Store) dashboardFleet(ctx context.Context, from, to, now time.Time, window time.Duration) (DashboardFleet, error) {
	instances, err := s.ListInstances(ctx)
	if err != nil {
		return DashboardFleet{}, err
	}
	agents, err := s.ListAgents(ctx)
	if err != nil {
		return DashboardFleet{}, err
	}
	counts := map[string]int64{}
	where, args := eventConditions(EventFilter{From: from, To: to}, true)
	rows, err := s.db.QueryContext(ctx, "SELECT instance_id, COUNT(*) FROM audit_events "+where+" GROUP BY instance_id", args...)
	if err != nil {
		return DashboardFleet{}, fmt.Errorf("dashboard fleet events: %w", err)
	}
	defer rows.Close()
	for rows.Next() {
		var id string
		var n int64
		if err := rows.Scan(&id, &n); err != nil {
			return DashboardFleet{}, fmt.Errorf("scan fleet events: %w", err)
		}
		counts[id] = n
	}
	if err := rows.Err(); err != nil {
		return DashboardFleet{}, fmt.Errorf("iterate fleet events: %w", err)
	}
	online := func(seen time.Time) bool { return !seen.IsZero() && now.Sub(seen) <= window }
	type agentSummary struct {
		seen   time.Time
		online bool
	}
	byInstance := map[string]agentSummary{}
	fleet := DashboardFleet{Instances: len(instances), Items: make([]FleetItem, 0, len(instances))}
	for _, a := range agents {
		on := online(a.LastSeenAt)
		if on {
			fleet.AgentsOnline++
		} else {
			fleet.AgentsOffline++
		}
		sum := byInstance[a.InstanceID]
		if a.LastSeenAt.After(sum.seen) {
			sum.seen = a.LastSeenAt
		}
		sum.online = sum.online || on
		byInstance[a.InstanceID] = sum
	}
	for _, i := range instances {
		sum, has := byInstance[i.ID]
		if !has {
			fleet.InstancesWithoutAgent++
		}
		fleet.Items = append(fleet.Items, FleetItem{
			ID: i.ID, Name: i.Name, AgentOnline: sum.online, AgentLastSeenAt: sum.seen,
			LastEventAt: i.LastEventAt, EventsInRange: counts[i.ID],
		})
	}
	return fleet, nil
}

func (s *Store) dashboardIncidents(ctx context.Context) (DashboardIncidents, error) {
	var out DashboardIncidents
	rows, err := s.db.QueryContext(ctx, `SELECT status, COUNT(*) FROM alarm_incidents
		WHERE status IN (?, ?) GROUP BY status`, IncidentOpen, IncidentAcknowledged)
	if err != nil {
		return out, fmt.Errorf("dashboard incident counts: %w", err)
	}
	defer rows.Close()
	for rows.Next() {
		var status string
		var n int
		if err := rows.Scan(&status, &n); err != nil {
			return out, fmt.Errorf("scan incident counts: %w", err)
		}
		if status == IncidentOpen {
			out.Open = n
		} else {
			out.Ack = n
		}
	}
	if err := rows.Err(); err != nil {
		return out, fmt.Errorf("iterate incident counts: %w", err)
	}
	latest, err := s.ListIncidents(ctx, "", IncidentOpen, IncidentAcknowledged)
	if err != nil {
		return out, err
	}
	if len(latest) > DashboardIncidentLimit {
		latest = latest[:DashboardIncidentLimit]
	}
	out.Latest = latest
	return out, nil
}
