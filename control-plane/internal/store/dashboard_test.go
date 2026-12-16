package store_test

import (
	"context"
	"errors"
	"fmt"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

var dashNow = time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)

func dashEvent(id, instance, category string, success bool, principal, host string, at time.Time, seq uint64) store.Event {
	var h *string
	if host != "" {
		h = strPtr(host)
	}
	return store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance, Engine: "sql_server",
		Category: category, Action: "ACTION", Principal: principal, ClientHost: h, Success: success,
		Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}",
	}
}

func seedDashboard(t *testing.T) *store.Store {
	t.Helper()
	s, _ := openTemp(t)
	ctx := context.Background()
	day := func(d, h, m, sec int) time.Time { return time.Date(2026, 2, d, h, m, sec, 0, time.UTC) }
	events := []store.Event{
		dashEvent("e1", "i1", "login", false, "sa", "203.0.113.7", day(10, 10, 10, 0), 1),
		dashEvent("e2", "i1", "login", false, "sa", "203.0.113.7", day(10, 9, 50, 0), 2),
		dashEvent("e3", "i1", "login", true, "alice", "10.0.0.1", day(10, 9, 55, 0), 3),
		dashEvent("e4", "i2", "ddl", true, "alice", "", day(10, 9, 5, 0), 4),
		dashEvent("e5", "i2", "permission", false, "bob", "198.51.100.2", day(9, 12, 30, 0), 5),
		dashEvent("e6", "i1", "dml", true, "alice", "10.0.0.1", day(9, 11, 0, 0), 6),
		dashEvent("e7", "i1", "admin", true, "alice", "10.0.0.1", day(9, 10, 59, 59), 7),
		dashEvent("e8", "i1", "login", false, "mallory", "192.0.2.1", day(3, 12, 0, 0), 8),
	}
	for _, e := range events {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	if err := s.UpsertAgent(ctx, "a1", "i1", "1", dashNow.Add(-time.Minute)); err != nil {
		t.Fatal(err)
	}
	if err := s.UpsertAgent(ctx, "a2", "i2", "1", dashNow.Add(-10*time.Minute)); err != nil {
		t.Fatal(err)
	}
	if err := s.CreateInstance(ctx, store.InstanceRecord{ID: "i3", Name: "third", Engine: "sql_server"}); err != nil {
		t.Fatal(err)
	}
	return s
}

func dash(t *testing.T, s *store.Store, rng, instance string) store.Dashboard {
	t.Helper()
	d, err := s.Dashboard(context.Background(), store.DashboardParams{
		Range: rng, InstanceID: instance, Now: dashNow, OnlineWindow: 2 * time.Minute,
	})
	if err != nil {
		t.Fatalf("dashboard %s: %v", rng, err)
	}
	return d
}

func TestDashboardBucketsAndZeroFill(t *testing.T) {
	s := seedDashboard(t)
	tests := []struct {
		rng        string
		buckets    int
		bucketSecs int
		from, to   time.Time
		events     int64
	}{
		{"24h", 24, 3600, time.Date(2026, 2, 9, 11, 0, 0, 0, time.UTC), time.Date(2026, 2, 10, 11, 0, 0, 0, time.UTC), 6},
		{"7d", 28, 21600, time.Date(2026, 2, 3, 12, 0, 0, 0, time.UTC), time.Date(2026, 2, 10, 12, 0, 0, 0, time.UTC), 8},
		{"30d", 30, 86400, time.Date(2026, 1, 12, 0, 0, 0, 0, time.UTC), time.Date(2026, 2, 11, 0, 0, 0, 0, time.UTC), 8},
	}
	for _, tc := range tests {
		t.Run(tc.rng, func(t *testing.T) {
			d := dash(t, s, tc.rng, "")
			if !d.From.Equal(tc.from) || !d.To.Equal(tc.to) || d.BucketSeconds != tc.bucketSecs {
				t.Fatalf("range = %v..%v bucket %d", d.From, d.To, d.BucketSeconds)
			}
			if len(d.Series) != tc.buckets {
				t.Fatalf("series len = %d, want %d", len(d.Series), tc.buckets)
			}
			var sum int64
			for i, p := range d.Series {
				if want := tc.from.Add(time.Duration(i*tc.bucketSecs) * time.Second); !p.Start.Equal(want) {
					t.Fatalf("series[%d].Start = %v, want %v", i, p.Start, want)
				}
				for _, c := range p.Categories {
					sum += c
				}
			}
			if sum != tc.events || d.Totals.Events != tc.events {
				t.Errorf("series sum %d, total %d, want %d", sum, d.Totals.Events, tc.events)
			}
		})
	}
}

func TestDashboardTotalsSeriesAndTops24h(t *testing.T) {
	d := dash(t, seedDashboard(t), "24h", "")
	if d.Totals != (store.DashboardTotals{Events: 6, Failed: 3, FailedLogins: 2, DDL: 1, Permission: 1}) {
		t.Errorf("totals = %+v", d.Totals)
	}
	wantCat := map[string]int64{"login": 3, "ddl": 1, "dml": 1, "permission": 1, "admin": 0}
	for k, v := range wantCat {
		if d.ByCategory[k] != v {
			t.Errorf("by_category[%s] = %d, want %d", k, d.ByCategory[k], v)
		}
	}
	if p := d.Series[0]; p.Categories["dml"] != 1 || p.Failed != 0 {
		t.Errorf("series[0] = %+v", p)
	}
	if p := d.Series[1]; p.Categories["permission"] != 1 || p.Failed != 1 {
		t.Errorf("series[1] = %+v", p)
	}
	if p := d.Series[22]; p.Categories["login"] != 2 || p.Categories["ddl"] != 1 || p.Failed != 1 {
		t.Errorf("series[22] = %+v", p)
	}
	if p := d.Series[23]; p.Categories["login"] != 1 || p.Failed != 1 {
		t.Errorf("series[23] = %+v", p)
	}
	if len(d.TopFailedPrincipals) != 2 || d.TopFailedPrincipals[0].Key != "sa" || d.TopFailedPrincipals[0].Count != 2 ||
		!d.TopFailedPrincipals[0].LastAt.Equal(time.Date(2026, 2, 10, 10, 10, 0, 0, time.UTC)) ||
		d.TopFailedPrincipals[1].Key != "bob" {
		t.Errorf("top principals = %+v", d.TopFailedPrincipals)
	}
	if len(d.TopFailedHosts) != 2 || d.TopFailedHosts[0].Key != "203.0.113.7" || d.TopFailedHosts[0].Count != 2 ||
		d.TopFailedHosts[1].Key != "198.51.100.2" {
		t.Errorf("top hosts = %+v", d.TopFailedHosts)
	}
	if got := idsOf(d.RecentChanges); !equalStrings(got, []string{"e4", "e5"}) {
		t.Errorf("recent changes = %v, want [e4 e5]", got)
	}
}

func TestDashboardInstanceScopeKeepsFleet(t *testing.T) {
	s := seedDashboard(t)
	all, one := dash(t, s, "24h", ""), dash(t, s, "24h", "i1")
	if one.Totals != (store.DashboardTotals{Events: 4, Failed: 2, FailedLogins: 2}) {
		t.Errorf("i1 totals = %+v", one.Totals)
	}
	if len(one.RecentChanges) != 0 || len(one.TopFailedPrincipals) != 1 {
		t.Errorf("i1 recent=%d principals=%d", len(one.RecentChanges), len(one.TopFailedPrincipals))
	}
	if fmt.Sprint(one.Fleet) != fmt.Sprint(all.Fleet) {
		t.Errorf("fleet changed with instance scope:\n%v\n%v", all.Fleet, one.Fleet)
	}
}

func TestDashboardFleet(t *testing.T) {
	f := dash(t, seedDashboard(t), "24h", "").Fleet
	if f.Instances != 3 || f.AgentsOnline != 1 || f.AgentsOffline != 1 || f.InstancesWithoutAgent != 1 {
		t.Fatalf("fleet = %+v", f)
	}
	if len(f.Items) != 3 {
		t.Fatalf("items = %d", len(f.Items))
	}
	want := []struct {
		id     string
		online bool
		seen   bool
		events int64
	}{{"i1", true, true, 4}, {"i2", false, true, 2}, {"i3", false, false, 0}}
	for i, w := range want {
		it := f.Items[i]
		if it.ID != w.id || it.AgentOnline != w.online || it.AgentLastSeenAt.IsZero() == w.seen || it.EventsInRange != w.events {
			t.Errorf("item %d = %+v", i, it)
		}
	}
	if !f.Items[0].LastEventAt.Equal(time.Date(2026, 2, 10, 10, 10, 0, 0, time.UTC)) || !f.Items[2].LastEventAt.IsZero() {
		t.Errorf("last event times = %v, %v", f.Items[0].LastEventAt, f.Items[2].LastEventAt)
	}
}

func TestDashboardTopListsLimit(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	for i := 1; i <= 12; i++ {
		at := dashNow.Add(-time.Duration(i) * time.Minute)
		e := dashEvent(fmt.Sprintf("f%02d", i), "i1", "login", false, fmt.Sprintf("p%02d", i), fmt.Sprintf("10.0.0.%d", i), at, uint64(i))
		if err := s.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	d := dash(t, s, "24h", "")
	if len(d.TopFailedPrincipals) != 10 || len(d.TopFailedHosts) != 10 {
		t.Fatalf("top lens = %d, %d, want 10", len(d.TopFailedPrincipals), len(d.TopFailedHosts))
	}
	if d.TopFailedPrincipals[0].Key != "p01" || d.TopFailedPrincipals[9].Key != "p10" {
		t.Errorf("tie order = %v..%v", d.TopFailedPrincipals[0].Key, d.TopFailedPrincipals[9].Key)
	}
}

func TestDashboardRecentChangesLimit(t *testing.T) {
	s, _ := openTemp(t)
	for i := 1; i <= 12; i++ {
		e := dashEvent(fmt.Sprintf("c%02d", i), "i1", "ddl", true, "a", "", dashNow.Add(-time.Duration(i)*time.Minute), uint64(i))
		if err := s.Insert(context.Background(), e); err != nil {
			t.Fatal(err)
		}
	}
	d := dash(t, s, "24h", "")
	if len(d.RecentChanges) != 10 || d.RecentChanges[0].ID != "c01" || d.RecentChanges[9].ID != "c10" {
		t.Errorf("recent = %v", idsOf(d.RecentChanges))
	}
}

func TestDashboardIncidents(t *testing.T) {
	s := seedDashboard(t)
	ctx := context.Background()
	rule, err := s.CreateRule(ctx, store.AlarmRule{Name: "r", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, dashNow)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for i := 0; i < 8; i++ {
		inc, err := s.OpenIncident(ctx, rule.ID, fmt.Sprintf("k%d", i), 1, dashNow.Add(time.Duration(i)*time.Minute), dashNow)
		if err != nil {
			t.Fatal(err)
		}
		ids = append(ids, inc.ID)
	}
	if err := s.AckIncident(ctx, ids[0]); err != nil {
		t.Fatal(err)
	}
	if err := s.ResolveIncident(ctx, ids[1], dashNow); err != nil {
		t.Fatal(err)
	}
	inc := dash(t, s, "24h", "i2").Incidents
	if inc.Open != 6 || inc.Ack != 1 {
		t.Errorf("open=%d ack=%d, want 6 and 1", inc.Open, inc.Ack)
	}
	want := []string{ids[7], ids[6], ids[5], ids[4], ids[3]}
	if len(inc.Latest) != 5 {
		t.Fatalf("latest = %d", len(inc.Latest))
	}
	for i, w := range want {
		if inc.Latest[i].ID != w {
			t.Errorf("latest[%d] = %s, want %s", i, inc.Latest[i].ID, w)
		}
	}
}

func TestDashboardInvalidRange(t *testing.T) {
	s, _ := openTemp(t)
	_, err := s.Dashboard(context.Background(), store.DashboardParams{Range: "1h", Now: dashNow})
	if !errors.Is(err, store.ErrInvalidDashboardRange) {
		t.Fatalf("err = %v", err)
	}
	if store.ValidDashboardRange("1h") || !store.ValidDashboardRange("7d") || !store.ValidDashboardRange("all") {
		t.Error("ValidDashboardRange wrong")
	}
}

func TestDashboardAllRangeDailyBucketsAndTotals(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	day := func(d, h, m int) time.Time { return time.Date(2026, 2, d, h, m, 0, 0, time.UTC) }
	events := []store.Event{
		dashEvent("a1", "i1", "login", false, "sa", "203.0.113.7", day(1, 9, 0), 1),
		dashEvent("a2", "i1", "login", true, "alice", "10.0.0.1", day(1, 10, 0), 2),
		dashEvent("a3", "i1", "ddl", true, "alice", "", day(4, 23, 30), 3),
		dashEvent("a4", "i2", "permission", false, "bob", "198.51.100.2", day(5, 0, 0), 4),
		dashEvent("a5", "i1", "dml", true, "alice", "10.0.0.1", day(9, 12, 0), 5),
		dashEvent("a6", "i1", "admin", true, "alice", "10.0.0.1", day(10, 10, 0), 6),
	}
	for _, e := range events {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	d := dash(t, s, "all", "")
	wantFrom := time.Date(2026, 2, 1, 0, 0, 0, 0, time.UTC)
	wantTo := time.Date(2026, 2, 11, 0, 0, 0, 0, time.UTC)
	if !d.From.Equal(wantFrom) || !d.To.Equal(wantTo) || d.BucketSeconds != 86400 {
		t.Fatalf("range = %v..%v bucket %d", d.From, d.To, d.BucketSeconds)
	}
	if len(d.Series) != 10 {
		t.Fatalf("series len = %d, want 10", len(d.Series))
	}
	var eventsSum, failedSum int64
	catSum := map[string]int64{}
	for i, p := range d.Series {
		if want := wantFrom.Add(time.Duration(i) * 24 * time.Hour); !p.Start.Equal(want) {
			t.Fatalf("series[%d].Start = %v, want %v", i, p.Start, want)
		}
		for c, n := range p.Categories {
			catSum[c] += n
			eventsSum += n
		}
		failedSum += p.Failed
	}
	if eventsSum != 6 || failedSum != 2 || d.Totals != (store.DashboardTotals{Events: 6, Failed: 2, FailedLogins: 1, DDL: 1, Permission: 1}) {
		t.Errorf("series events=%d failed=%d totals=%+v", eventsSum, failedSum, d.Totals)
	}
	wantCat := map[string]int64{"login": 2, "ddl": 1, "dml": 1, "permission": 1, "admin": 1}
	for c, want := range wantCat {
		if d.ByCategory[c] != want || catSum[c] != want {
			t.Errorf("by_category[%s] = %d series=%d, want %d", c, d.ByCategory[c], catSum[c], want)
		}
	}
	for _, i := range []int{1, 2, 5, 6, 7} {
		p := d.Series[i]
		if p.Categories["login"]+p.Categories["ddl"]+p.Categories["dml"]+p.Categories["permission"]+p.Categories["admin"] != 0 || p.Failed != 0 {
			t.Errorf("series[%d] should be zero-filled: %+v", i, p)
		}
	}
	if p := d.Series[0]; p.Categories["login"] != 2 || p.Failed != 1 {
		t.Errorf("series[0] = %+v", p)
	}
	if p := d.Series[3]; p.Categories["ddl"] != 1 {
		t.Errorf("series[3] = %+v", p)
	}
	if p := d.Series[4]; p.Categories["permission"] != 1 || p.Failed != 1 {
		t.Errorf("series[4] = %+v", p)
	}
	if p := d.Series[8]; p.Categories["dml"] != 1 {
		t.Errorf("series[8] = %+v", p)
	}
	if p := d.Series[9]; p.Categories["admin"] != 1 {
		t.Errorf("series[9] = %+v", p)
	}
}

func TestDashboardAllRangeEmptyStore(t *testing.T) {
	s, _ := openTemp(t)
	d := dash(t, s, "all", "")
	from := time.Date(2026, 2, 10, 0, 0, 0, 0, time.UTC)
	to := time.Date(2026, 2, 11, 0, 0, 0, 0, time.UTC)
	if !d.From.Equal(from) || !d.To.Equal(to) || d.BucketSeconds != 86400 {
		t.Fatalf("range = %v..%v bucket %d", d.From, d.To, d.BucketSeconds)
	}
	if len(d.Series) != 1 || !d.Series[0].Start.Equal(from) {
		t.Fatalf("series = %+v", d.Series)
	}
	if d.Totals != (store.DashboardTotals{}) {
		t.Errorf("totals = %+v", d.Totals)
	}
	for c, n := range d.ByCategory {
		if n != 0 {
			t.Errorf("by_category[%s] = %d, want 0", c, n)
		}
	}
	for c, n := range d.Series[0].Categories {
		if n != 0 {
			t.Errorf("series[0].%s = %d, want 0", c, n)
		}
	}
	if len(d.TopFailedPrincipals) != 0 || len(d.TopFailedHosts) != 0 || len(d.RecentChanges) != 0 {
		t.Errorf("top/recent not empty: %d/%d/%d", len(d.TopFailedPrincipals), len(d.TopFailedHosts), len(d.RecentChanges))
	}
}

func TestDashboardAllRangeVeryOldEventCapsBuckets(t *testing.T) {
	s, _ := openTemp(t)
	earliest := dashNow.Add(-400 * 24 * time.Hour)
	e := dashEvent("old", "i1", "login", false, "sa", "203.0.113.7", earliest, 1)
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
	d := dash(t, s, "all", "")
	if d.BucketSeconds != 2*86400 {
		t.Fatalf("bucket_seconds = %d, want %d", d.BucketSeconds, 2*86400)
	}
	if len(d.Series) > 200 || len(d.Series) == 0 {
		t.Fatalf("series len = %d, want 1..200", len(d.Series))
	}
	wantFrom := time.Date(2025, 1, 6, 0, 0, 0, 0, time.UTC)
	wantTo := time.Date(2026, 2, 11, 0, 0, 0, 0, time.UTC)
	if !d.From.Equal(wantFrom) || !d.To.Equal(wantTo) {
		t.Fatalf("range = %v..%v", d.From, d.To)
	}
	var sum int64
	for i, p := range d.Series {
		if want := wantFrom.Add(time.Duration(i*d.BucketSeconds) * time.Second); !p.Start.Equal(want) {
			t.Fatalf("series[%d].Start = %v, want %v", i, p.Start, want)
		}
		for _, n := range p.Categories {
			sum += n
		}
	}
	if sum != 1 || d.Totals.Events != 1 || d.ByCategory["login"] != 1 || d.Series[0].Categories["login"] != 1 {
		t.Errorf("old event lost: series sum=%d totals=%+v by_cat=%v first=%+v", sum, d.Totals, d.ByCategory, d.Series[0])
	}
}

func TestDashboardAllRangeInstanceScope(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	i1 := dashEvent("s1", "i1", "login", false, "sa", "203.0.113.7", time.Date(2026, 2, 5, 10, 0, 0, 0, time.UTC), 1)
	i2 := dashEvent("s2", "i2", "ddl", true, "alice", "", time.Date(2026, 1, 20, 10, 0, 0, 0, time.UTC), 2)
	for _, e := range []store.Event{i1, i2} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	d1 := dash(t, s, "all", "i1")
	if !d1.From.Equal(time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)) || len(d1.Series) != 6 ||
		d1.Totals != (store.DashboardTotals{Events: 1, Failed: 1, FailedLogins: 1}) ||
		d1.ByCategory["login"] != 1 || d1.ByCategory["ddl"] != 0 {
		t.Errorf("i1 all = from %v len %d totals %+v by_cat %v", d1.From, len(d1.Series), d1.Totals, d1.ByCategory)
	}
	d2 := dash(t, s, "all", "i2")
	if !d2.From.Equal(time.Date(2026, 1, 20, 0, 0, 0, 0, time.UTC)) || len(d2.Series) != 22 ||
		d2.Totals != (store.DashboardTotals{Events: 1, DDL: 1}) || d2.ByCategory["ddl"] != 1 || d2.ByCategory["login"] != 0 {
		t.Errorf("i2 all = from %v len %d totals %+v by_cat %v", d2.From, len(d2.Series), d2.Totals, d2.ByCategory)
	}
	none := dash(t, s, "all", "nope")
	if !none.From.Equal(time.Date(2026, 2, 10, 0, 0, 0, 0, time.UTC)) || len(none.Series) != 1 || none.Totals != (store.DashboardTotals{}) {
		t.Errorf("unknown instance all = from %v len %d totals %+v", none.From, len(none.Series), none.Totals)
	}
}

func TestDashboardEmptyStore(t *testing.T) {
	s, _ := openTemp(t)
	d := dash(t, s, "30d", "")
	if len(d.Series) != 30 || d.Totals != (store.DashboardTotals{}) || d.Fleet.Instances != 0 ||
		len(d.TopFailedPrincipals) != 0 || len(d.RecentChanges) != 0 || len(d.Fleet.Items) != 0 {
		t.Errorf("empty dashboard = %+v", d)
	}
}
