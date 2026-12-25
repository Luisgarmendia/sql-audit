package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"slices"
	"sort"
	"time"
)

// Dashboard range identifiers accepted by DashboardParams.Range.
const (
	DashboardRange1h  = "1h"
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

// ErrInvalidDashboardRange is returned for a range other than 1h, 24h, 7d, 30d or all.
var ErrInvalidDashboardRange = errors.New("invalid dashboard range")

// dashboardCategories are the categories reported in by_category and series.
var dashboardCategories = []string{"login", "ddl", "dml", "permission", "admin"}

type dashboardRangeSpec struct {
	span   time.Duration
	bucket time.Duration
}

var dashboardRanges = map[string]dashboardRangeSpec{
	DashboardRange1h:  {time.Hour, 5 * time.Minute},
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

// DashboardParams selects the dashboard window. InstanceID and DatabaseName
// "" cover every instance and database; OnlineWindow is how recently an agent
// must have reported to count as online.
type DashboardParams struct {
	Range        string
	InstanceID   string
	DatabaseName string
	Now          time.Time
	OnlineWindow time.Duration
	// Location is the platform time zone; nil means UTC.
	Location *time.Location
}

// DashboardTotals are the headline counts of the range.
type DashboardTotals struct {
	Events       int64
	Failed       int64
	FailedLogins int64
	DDL          int64
	Permission   int64
}

// DashboardPrevious is the headline count of the window immediately before the
// selected one; Dashboard.Previous is nil for the all range.
type DashboardPrevious struct {
	Events       int64
	Failed       int64
	FailedLogins int64
	DDL          int64
	Permission   int64
}

// DashboardDatabaseCount is one row of the by-database breakdown.
type DashboardDatabaseCount struct {
	InstanceID   string
	DatabaseName string
	Count        int64
}

// DashboardNameCount is one row of a name breakdown (objects, applications).
type DashboardNameCount struct {
	Name  string
	Count int64
}

// DashboardAgentVersion is one row of the agent-version distribution.
type DashboardAgentVersion struct {
	Version string
	Count   int64
}

// DashboardInstanceRef references an instance by id and display name.
type DashboardInstanceRef struct {
	ID   string
	Name string
}

// DashboardPoint is one zero-filled time bucket, [Start, End).
type DashboardPoint struct {
	Start      time.Time
	End        time.Time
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

// DashboardFleet summarizes instances and agents, scoped to the instance when
// the dashboard instance filter is set.
type DashboardFleet struct {
	Instances             int
	AgentsOnline          int
	AgentsOffline         int
	InstancesWithoutAgent int
	Items                 []FleetItem
}

// DashboardIncidents counts active incidents and lists the newest ones.
type DashboardIncidents struct {
	Open int
	Ack  int
	// Latest is the newest active incidents by opened_at (legacy list).
	Latest []Incident
	// Recent is the newest active incidents by last_event_at.
	Recent []Incident
}

// Dashboard is the aggregated management view for one range.
type Dashboard struct {
	From                      time.Time
	To                        time.Time
	BucketSeconds             int
	Totals                    DashboardTotals
	Previous                  *DashboardPrevious
	ByCategory                map[string]int64
	Series                    []DashboardPoint
	TopFailedPrincipals       []TopCount
	TopFailedHosts            []TopCount
	RecentChanges             []Event
	Fleet                     DashboardFleet
	Incidents                 DashboardIncidents
	ByDatabase                []DashboardDatabaseCount
	TopObjects                []DashboardNameCount
	TopApplications           []DashboardNameCount
	RecentIncidents           []Incident
	AgentsByVersion           []DashboardAgentVersion
	CertsExpiring30d          int64
	InstancesWithoutInventory []DashboardInstanceRef
	Attention                 DashboardAttention
}

// Dashboard aggregates events, fleet and incidents for the management view.
// The window is [From, To), aligned in p.Location: see dashboardBuckets and
// dashboardAllBuckets. Series holds every bucket in ascending order,
// zero-filled; the buckets tile the window. BucketSeconds is the nominal width:
// a bucket is longer or shorter around a DST change. Instants are returned in
// UTC. Events are aggregated in SQL, never loaded wholesale.
func (s *Store) Dashboard(ctx context.Context, p DashboardParams) (Dashboard, error) {
	if !ValidDashboardRange(p.Range) {
		return Dashboard{}, fmt.Errorf("dashboard range %q: %w", p.Range, ErrInvalidDashboardRange)
	}
	now := p.Now.UTC()
	loc := p.Location
	if loc == nil {
		loc = time.UTC
	}
	var edges []time.Time
	var prevFrom time.Time
	var bucket time.Duration
	if p.Range == DashboardRangeAll {
		var err error
		edges, bucket, err = s.dashboardAllBuckets(ctx, EventFilter{InstanceID: p.InstanceID, DatabaseName: p.DatabaseName}, now, loc)
		if err != nil {
			return Dashboard{}, err
		}
	} else {
		spec := dashboardRanges[p.Range]
		bucket = spec.bucket
		edges, prevFrom = dashboardBuckets(spec, now, loc)
	}
	n := len(edges) - 1
	from, to := edges[0].UTC(), edges[n].UTC()
	d := Dashboard{
		From: from, To: to, BucketSeconds: int(bucket / time.Second),
		ByCategory: make(map[string]int64, len(dashboardCategories)),
	}
	for _, c := range dashboardCategories {
		d.ByCategory[c] = 0
	}
	d.Series = make([]DashboardPoint, n)
	for i := range d.Series {
		pt := DashboardPoint{Start: edges[i].UTC(), End: edges[i+1].UTC(), Categories: make(map[string]int64, len(dashboardCategories))}
		for _, c := range dashboardCategories {
			pt.Categories[c] = 0
		}
		d.Series[i] = pt
	}
	scope := EventFilter{InstanceID: p.InstanceID, DatabaseName: p.DatabaseName, From: from, To: to}
	if err := s.dashboardSeries(ctx, &d, scope, bucket); err != nil {
		return Dashboard{}, err
	}
	var err error
	if p.Range != DashboardRangeAll {
		var previous DashboardPrevious
		if previous, err = s.dashboardPrevious(ctx, scope, prevFrom); err != nil {
			return Dashboard{}, err
		}
		d.Previous = &previous
	}
	if d.TopFailedPrincipals, err = s.topFailed(ctx, scope, "principal"); err != nil {
		return Dashboard{}, err
	}
	if d.TopFailedHosts, err = s.topFailed(ctx, scope, "client_host"); err != nil {
		return Dashboard{}, err
	}
	if d.RecentChanges, err = s.recentChanges(ctx, scope); err != nil {
		return Dashboard{}, err
	}
	if d.ByDatabase, err = s.dashboardByDatabase(ctx, scope); err != nil {
		return Dashboard{}, err
	}
	if d.TopObjects, err = s.dashboardNamedTop(ctx, scope, "object_name"); err != nil {
		return Dashboard{}, err
	}
	if d.TopApplications, err = s.dashboardNamedTop(ctx, scope, "application_name"); err != nil {
		return Dashboard{}, err
	}
	if d.Fleet, err = s.dashboardFleet(ctx, p.InstanceID, from, to, now, p.OnlineWindow); err != nil {
		return Dashboard{}, err
	}
	if d.Incidents, err = s.dashboardIncidents(ctx, p.InstanceID); err != nil {
		return Dashboard{}, err
	}
	d.RecentIncidents = d.Incidents.Recent
	if d.AgentsByVersion, err = s.dashboardAgentsByVersion(ctx, p.InstanceID); err != nil {
		return Dashboard{}, err
	}
	if d.CertsExpiring30d, err = s.dashboardCertsExpiring(ctx, now, 30*24*time.Hour); err != nil {
		return Dashboard{}, err
	}
	if d.InstancesWithoutInventory, err = s.dashboardInstancesWithoutInventory(ctx, p.InstanceID); err != nil {
		return Dashboard{}, err
	}
	if d.Attention, err = s.dashboardAttention(ctx, from, to, now, p.InstanceID); err != nil {
		return Dashboard{}, err
	}
	return d, nil
}

// dashboardBuckets returns the bucket edges of a fixed range, the last one
// being the end of the bucket holding now, and the start of the previous window
// of as many buckets. Day buckets are local days and six-hour buckets start at
// 00, 06, 12 and 18 local time, so either may be shorter or longer around a DST
// change. Shorter buckets are fixed durations aligned in UTC.
func dashboardBuckets(spec dashboardRangeSpec, now time.Time, loc *time.Location) ([]time.Time, time.Time) {
	n := int(spec.span / spec.bucket)
	local := now.In(loc)
	year, month, day := local.Date()
	// edge(i) is the start of bucket i; bucket n-1 holds now.
	var edge func(i int) time.Time
	switch {
	case spec.bucket >= 24*time.Hour:
		edge = func(i int) time.Time { return StartOfDay(year, month, day+1-n+i, loc) }
	case spec.bucket > time.Hour:
		hours := int(spec.bucket / time.Hour)
		next := local.Hour()/hours + 1
		edge = func(i int) time.Time { return localSlotStart(year, month, day, (next-n+i)*hours, loc) }
	default:
		to := now.Truncate(spec.bucket).Add(spec.bucket)
		edge = func(i int) time.Time { return to.Add(time.Duration(i-n) * spec.bucket) }
	}
	edges := make([]time.Time, n+1)
	for i := range edges {
		edges[i] = edge(i)
	}
	return edges, edge(-n)
}

// dashboardAllBuckets returns the bucket edges of the all range: from the local
// midnight of the earliest matching event (or today when there are none) to the
// end of the current local day, in buckets of whole local days sized to cap the
// series near 200 points. The last bucket ends with the window.
func (s *Store) dashboardAllBuckets(ctx context.Context, scope EventFilter, now time.Time, loc *time.Location) ([]time.Time, time.Duration, error) {
	where, args := eventConditions(scope, true)
	var minAt sql.NullString
	if err := s.db.QueryRowContext(ctx, "SELECT MIN(occurred_at) FROM audit_events "+where, args...).Scan(&minAt); err != nil {
		return nil, 0, fmt.Errorf("dashboard earliest event: %w", err)
	}
	earliest := now
	if minAt.Valid && minAt.String != "" {
		t, err := time.Parse(timeLayout, minAt.String)
		if err != nil {
			return nil, 0, fmt.Errorf("parse dashboard earliest occurred_at: %w", err)
		}
		earliest = t.UTC()
		if earliest.After(now) {
			earliest = now
		}
	}
	bucketDays := 1
	if span := now.Sub(earliest); span > 0 {
		const target = dashboardAllMaxBuckets * 24 * time.Hour
		bucketDays = int((span + target - 1) / target)
		if bucketDays < 1 {
			bucketDays = 1
		}
	}
	year, month, day := earliest.In(loc).Date()
	lastYear, lastMonth, lastDay := now.In(loc).Date()
	// Calendar days are counted in UTC, where each one lasts 24 hours.
	days := int(time.Date(lastYear, lastMonth, lastDay, 0, 0, 0, 0, time.UTC).
		Sub(time.Date(year, month, day, 0, 0, 0, 0, time.UTC))/(24*time.Hour)) + 1
	n := min((days+bucketDays-1)/bucketDays, dashboardAllMaxBuckets)
	edges := make([]time.Time, n+1)
	for i := range n {
		edges[i] = StartOfDay(year, month, day+i*bucketDays, loc)
	}
	edges[n] = StartOfDay(lastYear, lastMonth, lastDay+1, loc)
	return edges, time.Duration(bucketDays) * 24 * time.Hour, nil
}

// dashboardSeries groups events by time, category and outcome in SQL (the
// stored text is fixed-width, so substr yields the group start) and folds the
// groups into the series buckets in Go.
func (s *Store) dashboardSeries(ctx context.Context, d *Dashboard, scope EventFilter, bucket time.Duration) error {
	where, args := eventConditions(scope, true)
	// Sub-hour buckets need minute groups and the others hour groups, unless a
	// local bucket edge falls within a UTC hour (zones such as +05:30): then
	// the group is the hour followed by the quarter digit, as in reports.
	quarters := bucket >= time.Hour && slices.ContainsFunc(d.Series, func(p DashboardPoint) bool { return p.Start.Minute() != 0 || p.End.Minute() != 0 })
	groupExpr, groupLayout := "substr(occurred_at, 1, 13)", "2006-01-02T15"
	switch {
	case bucket < time.Hour:
		groupExpr, groupLayout = "substr(occurred_at, 1, 16)", "2006-01-02T15:04"
	case quarters:
		groupExpr, groupLayout = "substr(occurred_at, 1, 14) || (CAST(substr(occurred_at, 15, 2) AS INTEGER) / 15)", "2006-01-02T15:04"
	}
	rows, err := s.db.QueryContext(ctx, `SELECT `+groupExpr+`, category, success, COUNT(*)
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
		if quarters {
			last := len(hour) - 1
			hour = hour[:last] + [...]string{"00", "15", "30", "45"}[hour[last]-'0']
		}
		t, err := time.Parse(groupLayout, hour)
		if err != nil {
			return fmt.Errorf("parse dashboard hour %q: %w", hour, err)
		}
		// The query is limited to the window, so only the first bucket ending
		// after the group can hold it.
		idx := min(sort.Search(len(d.Series), func(i int) bool { return d.Series[i].End.After(t) }), len(d.Series)-1)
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

func (s *Store) dashboardFleet(ctx context.Context, instanceID string, from, to, now time.Time, window time.Duration) (DashboardFleet, error) {
	instances, err := s.ListInstances(ctx)
	if err != nil {
		return DashboardFleet{}, err
	}
	if instanceID != "" {
		instances = slices.DeleteFunc(instances, func(i Instance) bool { return i.ID != instanceID })
	}
	agents, err := s.ListAgents(ctx)
	if err != nil {
		return DashboardFleet{}, err
	}
	if instanceID != "" {
		agents = slices.DeleteFunc(agents, func(a Agent) bool { return a.InstanceID != instanceID })
	}
	counts := map[string]int64{}
	where, args := eventConditions(EventFilter{InstanceID: instanceID, From: from, To: to}, true)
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

func (s *Store) dashboardIncidents(ctx context.Context, instanceID string) (DashboardIncidents, error) {
	out := DashboardIncidents{Latest: []Incident{}, Recent: []Incident{}}
	all, err := s.ListIncidents(ctx, "", IncidentOpen, IncidentAcknowledged)
	if err != nil {
		return out, err
	}
	if instanceID != "" {
		rules, err := s.ListRules(ctx)
		if err != nil {
			return out, err
		}
		byID := make(map[string]AlarmRule, len(rules))
		for _, r := range rules {
			byID[r.ID] = r
		}
		filtered := make([]Incident, 0, len(all))
		for _, inc := range all {
			rule, ok := byID[inc.RuleID]
			if incidentMatchesInstance(inc, rule, ok, instanceID) {
				filtered = append(filtered, inc)
			}
		}
		all = filtered
	}
	for _, inc := range all {
		switch inc.Status {
		case IncidentOpen:
			out.Open++
		case IncidentAcknowledged:
			out.Ack++
		}
	}
	if len(all) > DashboardIncidentLimit {
		out.Latest = append(out.Latest, all[:DashboardIncidentLimit]...)
	} else {
		out.Latest = append(out.Latest, all...)
	}
	recent := slices.Clone(all)
	sort.SliceStable(recent, func(i, j int) bool {
		if !recent[i].LastEventAt.Equal(recent[j].LastEventAt) {
			return recent[i].LastEventAt.After(recent[j].LastEventAt)
		}
		return recent[i].ID < recent[j].ID
	})
	if len(recent) > DashboardIncidentLimit {
		recent = recent[:DashboardIncidentLimit]
	}
	out.Recent = append(out.Recent, recent...)
	return out, nil
}

// dashboardPrevious aggregates the headline counters of [from, scope.From), the
// window of as many buckets immediately before scope's window.
func (s *Store) dashboardPrevious(ctx context.Context, scope EventFilter, from time.Time) (DashboardPrevious, error) {
	prev := scope
	prev.To = scope.From
	prev.From = from
	where, args := eventConditions(prev, true)
	var out DashboardPrevious
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*),
		COALESCE(SUM(CASE WHEN success = 0 THEN 1 ELSE 0 END), 0),
		COALESCE(SUM(CASE WHEN success = 0 AND category = 'login' THEN 1 ELSE 0 END), 0),
		COALESCE(SUM(CASE WHEN category = 'ddl' THEN 1 ELSE 0 END), 0),
		COALESCE(SUM(CASE WHEN category = 'permission' THEN 1 ELSE 0 END), 0)
		FROM audit_events `+where, args...).Scan(&out.Events, &out.Failed, &out.FailedLogins, &out.DDL, &out.Permission); err != nil {
		return DashboardPrevious{}, fmt.Errorf("dashboard previous window: %w", err)
	}
	return out, nil
}

// dashboardByDatabase lists the busiest databases, ordered by count then
// instance and database. Rows without a database name are not a database.
func (s *Store) dashboardByDatabase(ctx context.Context, scope EventFilter) ([]DashboardDatabaseCount, error) {
	where, args := eventConditions(scope, true)
	where += " AND database_name IS NOT NULL AND database_name <> ''"
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, database_name, COUNT(*) AS n
		FROM audit_events `+where+`
		GROUP BY instance_id, database_name ORDER BY n DESC, instance_id, database_name LIMIT ?`,
		append(args, DashboardTopLimit)...)
	if err != nil {
		return nil, fmt.Errorf("dashboard by database: %w", err)
	}
	defer rows.Close()
	out := []DashboardDatabaseCount{}
	for rows.Next() {
		var row DashboardDatabaseCount
		if err := rows.Scan(&row.InstanceID, &row.DatabaseName, &row.Count); err != nil {
			return nil, fmt.Errorf("scan dashboard by database: %w", err)
		}
		out = append(out, row)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate dashboard by database: %w", err)
	}
	return out, nil
}

// dashboardNamedTop lists the most frequent non-empty values of column (an
// internal constant), ties broken by name.
func (s *Store) dashboardNamedTop(ctx context.Context, scope EventFilter, column string) ([]DashboardNameCount, error) {
	where, args := eventConditions(scope, true)
	where += " AND " + column + " IS NOT NULL AND " + column + " <> ''"
	rows, err := s.db.QueryContext(ctx, "SELECT "+column+", COUNT(*) AS n FROM audit_events "+where+
		" GROUP BY "+column+" ORDER BY n DESC, "+column+" LIMIT ?", append(args, DashboardTopLimit)...)
	if err != nil {
		return nil, fmt.Errorf("dashboard top %s: %w", column, err)
	}
	defer rows.Close()
	out := []DashboardNameCount{}
	for rows.Next() {
		var row DashboardNameCount
		if err := rows.Scan(&row.Name, &row.Count); err != nil {
			return nil, fmt.Errorf("scan dashboard top %s: %w", column, err)
		}
		out = append(out, row)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate dashboard top %s: %w", column, err)
	}
	return out, nil
}

// dashboardAgentsByVersion counts agents per reported version, including the
// empty version an agent that never reported a version leaves behind.
func (s *Store) dashboardAgentsByVersion(ctx context.Context, instanceID string) ([]DashboardAgentVersion, error) {
	q := `SELECT version, COUNT(*) AS n FROM agents`
	var args []any
	if instanceID != "" {
		q += ` WHERE instance_id = ?`
		args = append(args, instanceID)
	}
	q += ` GROUP BY version ORDER BY n DESC, version`
	rows, err := s.db.QueryContext(ctx, q, args...)
	if err != nil {
		return nil, fmt.Errorf("dashboard agents by version: %w", err)
	}
	defer rows.Close()
	out := []DashboardAgentVersion{}
	for rows.Next() {
		var row DashboardAgentVersion
		if err := rows.Scan(&row.Version, &row.Count); err != nil {
			return nil, fmt.Errorf("scan dashboard agent version: %w", err)
		}
		out = append(out, row)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate dashboard agent versions: %w", err)
	}
	return out, nil
}

// dashboardCertsExpiring counts non-revoked client certificates whose
// not_after falls in [now, now+within].
func (s *Store) dashboardCertsExpiring(ctx context.Context, now time.Time, within time.Duration) (int64, error) {
	var n int64
	err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM issued_certificates
		WHERE kind = ? AND revoked_at IS NULL AND not_after >= ? AND not_after <= ?`,
		CertKindClient, now.UTC().Format(timeLayout), now.Add(within).UTC().Format(timeLayout)).Scan(&n)
	if err != nil {
		return 0, fmt.Errorf("dashboard certificates expiring: %w", err)
	}
	return n, nil
}

// dashboardInstancesWithoutInventory lists instances with no inventory rows,
// ordered by name.
func (s *Store) dashboardInstancesWithoutInventory(ctx context.Context, instanceID string) ([]DashboardInstanceRef, error) {
	q := `SELECT i.id, i.name FROM instances i
		WHERE NOT EXISTS (SELECT 1 FROM inventory_tables t WHERE t.instance_id = i.id)`
	var args []any
	if instanceID != "" {
		q += ` AND i.id = ?`
		args = append(args, instanceID)
	}
	q += ` ORDER BY i.name, i.id LIMIT ?`
	args = append(args, DashboardTopLimit)
	rows, err := s.db.QueryContext(ctx, q, args...)
	if err != nil {
		return nil, fmt.Errorf("dashboard instances without inventory: %w", err)
	}
	defer rows.Close()
	out := []DashboardInstanceRef{}
	for rows.Next() {
		var ref DashboardInstanceRef
		if err := rows.Scan(&ref.ID, &ref.Name); err != nil {
			return nil, fmt.Errorf("scan dashboard instance without inventory: %w", err)
		}
		out = append(out, ref)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate dashboard instances without inventory: %w", err)
	}
	return out, nil
}
