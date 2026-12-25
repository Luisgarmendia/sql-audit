package store_test

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func attentionName(p *string) string {
	if p == nil {
		return "<nil>"
	}
	return *p
}

func attentionItemLine(it store.AttentionItem) string {
	last := "<nil>"
	if it.LastAt != nil {
		last = it.LastAt.UTC().Format(time.RFC3339)
	}
	return fmt.Sprintf("%s|%s|%s|%s|%s|%d|%s", it.Kind, it.Code, it.Severity,
		attentionName(it.InstanceID), attentionName(it.InstanceName), it.Count, last)
}

func TestDashboardAttentionAggregationScopeAndOrder(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	for _, rec := range []store.InstanceRecord{
		{ID: "i1", Name: "Alpha", Engine: "sql_server"},
		{ID: "i2", Name: "Beta", Engine: "sql_server"},
		{ID: "i3", Name: "Gamma", Engine: "sql_server"},
	} {
		if err := s.CreateInstance(ctx, rec); err != nil {
			t.Fatalf("create instance %s: %v", rec.ID, err)
		}
	}
	at := func(d, h, m int) time.Time { return time.Date(2026, 2, d, h, m, 0, 0, time.UTC) }
	for _, e := range []store.Event{
		dashEvent("a1", "i1", "login", true, "sa", "h", at(10, 8, 10), 1),
		dashEvent("a2", "i1", "login", true, "sa", "h", at(10, 9, 10), 2),
		dashEvent("a3", "i2", "login", true, "sa", "h", at(10, 7, 10), 3),
	} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	// Seal i1's 08:00 UTC hour (created at 08:30); 09:10 stays missing.
	sealAt := at(10, 8, 30)
	inserted, err := s.InsertIntegritySeal(ctx, store.IntegritySeal{
		InstanceID: "i1", PeriodStart: at(10, 8, 0), PeriodEnd: at(10, 9, 0), EventCount: 1,
		PrevHash: strings.Repeat("0", 64), Hash: strings.Repeat("a", 64), CreatedAt: sealAt,
	})
	if err != nil || !inserted {
		t.Fatalf("insert seal = %v, %v", inserted, err)
	}

	for _, d := range []store.NotificationDelivery{
		{ID: "f1", Source: store.DeliverySourceAlarm, SourceID: "x1", Status: store.DeliveryFailed, CreatedAt: at(10, 9, 0)},
		{ID: "f2", Source: store.DeliverySourceReport, SourceID: "x2", Status: store.DeliveryFailed, CreatedAt: at(10, 9, 30)},
		{ID: "s1", Source: store.DeliverySourceHealth, SourceID: "x3", Status: store.DeliverySent, CreatedAt: at(10, 9, 15)},
		{ID: "f3", Source: store.DeliverySourceTest, SourceID: "x4", Status: store.DeliveryFailed, CreatedAt: at(9, 10, 0)},
	} {
		if err := s.RecordNotificationDelivery(ctx, d); err != nil {
			t.Fatalf("record delivery %s: %v", d.ID, err)
		}
	}

	snapshot := func(values map[string]string) []store.BaselineItem {
		out := make([]store.BaselineItem, 0, len(values))
		for k, v := range values {
			out = append(out, store.BaselineItem{Section: "server_config", Key: k, Value: v})
		}
		return out
	}
	// i1: two baseline changes in range at 09:40.
	if _, err := s.ReplaceBaseline(ctx, "i1", snapshot(map[string]string{"a": "1", "b": "1"}), at(9, 12, 0)); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ReplaceBaseline(ctx, "i1", snapshot(map[string]string{"a": "2", "b": "2"}), at(10, 9, 40)); err != nil {
		t.Fatal(err)
	}
	// i2: one change before the range (excluded), one in range at 09:50.
	if _, err := s.ReplaceBaseline(ctx, "i2", snapshot(map[string]string{"x": "1"}), at(9, 8, 0)); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ReplaceBaseline(ctx, "i2", snapshot(map[string]string{"x": "2"}), at(9, 10, 0)); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ReplaceBaseline(ctx, "i2", snapshot(map[string]string{"x": "3"}), at(10, 9, 50)); err != nil {
		t.Fatal(err)
	}

	now := dashNow
	i1 := "i1"
	i2 := "i2"
	windows := []store.MaintenanceWindow{
		{InstanceID: &i1, StartsAt: now.Add(-2 * time.Hour), EndsAt: now.Add(2 * time.Hour), Note: "one"},
		{InstanceID: &i2, StartsAt: now.Add(-30 * time.Minute), EndsAt: now.Add(30 * time.Minute), Note: "two"},
		{StartsAt: now.Add(-time.Hour), EndsAt: now.Add(time.Hour), Note: "all"},
		{StartsAt: now.Add(-3 * time.Hour), EndsAt: now.Add(-time.Hour), Note: "expired"},
		{StartsAt: now.Add(time.Hour), EndsAt: now.Add(2 * time.Hour), Note: "future"},
	}
	windowIDs := map[string]string{}
	for _, w := range windows {
		created, err := s.CreateMaintenanceWindow(ctx, w, now)
		if err != nil {
			t.Fatalf("create maintenance %s: %v", w.Note, err)
		}
		windowIDs[w.Note] = created.ID
	}

	all := dash(t, s, "24h", "")
	a := all.Attention
	wantItems := []string{
		"delivery|deliveries_failed|warn|<nil>|<nil>|2|2026-02-10T09:30:00Z",
		"integrity|integrity_missing_hours|warn|i1|Alpha|1|2026-02-10T08:30:00Z",
		"integrity|integrity_missing_hours|warn|i2|Beta|1|<nil>",
		"baseline|baseline_changes|info|<nil>|<nil>|3|2026-02-10T09:50:00Z",
	}
	if len(a.Items) != len(wantItems) {
		t.Fatalf("attention items = %d %v, want %d %v", len(a.Items), a.Items, len(wantItems), wantItems)
	}
	for i, want := range wantItems {
		if got := attentionItemLine(a.Items[i]); got != want {
			t.Errorf("item[%d] = %s, want %s", i, got, want)
		}
	}
	if a.Integrity.LastSealAt == nil || !a.Integrity.LastSealAt.Equal(sealAt) || a.Integrity.MissingHours != 2 {
		t.Errorf("integrity summary = %+v, want last %v missing 2", a.Integrity, sealAt)
	}
	if len(a.Integrity.Instances) != 3 {
		t.Fatalf("integrity instances = %+v, want 3", a.Integrity.Instances)
	}
	for i, want := range []struct {
		id, name     string
		last         *time.Time
		missingHours int64
	}{
		{"i1", "Alpha", &sealAt, 1},
		{"i2", "Beta", nil, 1},
		{"i3", "Gamma", nil, 0},
	} {
		in := a.Integrity.Instances[i]
		if in.InstanceID != want.id || in.Name != want.name || in.MissingHours != want.missingHours ||
			(in.LastSealAt == nil) != (want.last == nil) || (want.last != nil && !in.LastSealAt.Equal(*want.last)) {
			t.Errorf("integrity instance[%d] = %+v, want %+v", i, in, want)
		}
	}
	if a.Deliveries.Failed != 2 || a.Deliveries.LastFailedAt == nil || !a.Deliveries.LastFailedAt.Equal(at(10, 9, 30)) {
		t.Errorf("deliveries = %+v", a.Deliveries)
	}
	if a.Baseline.Changes != 3 || a.Baseline.LastChangeAt == nil || !a.Baseline.LastChangeAt.Equal(at(10, 9, 50)) {
		t.Errorf("baseline = %+v", a.Baseline)
	}
	wantMaintenance := []struct{ note, instance, name string }{
		{"two", "i2", "Beta"},
		{"all", "", "<nil>"},
		{"one", "i1", "Alpha"},
	}
	if len(a.MaintenanceActive) != len(wantMaintenance) {
		t.Fatalf("maintenance active = %+v, want %d", a.MaintenanceActive, len(wantMaintenance))
	}
	for i, want := range wantMaintenance {
		w := a.MaintenanceActive[i]
		inst := ""
		if w.InstanceID != nil {
			inst = *w.InstanceID
		}
		if w.ID != windowIDs[want.note] || w.Note != want.note || inst != want.instance || attentionName(w.InstanceName) != want.name {
			t.Errorf("maintenance[%d] = %+v, want %+v", i, w, want)
		}
	}

	// Filtered to i1: integrity, baseline and maintenance follow the instance;
	// failed deliveries stay global because delivery rows carry no instance.
	one := dash(t, s, "24h", "i1").Attention
	if one.Integrity.LastSealAt == nil || !one.Integrity.LastSealAt.Equal(sealAt) || one.Integrity.MissingHours != 1 ||
		len(one.Integrity.Instances) != 1 || one.Integrity.Instances[0].InstanceID != "i1" {
		t.Errorf("i1 integrity = %+v", one.Integrity)
	}
	wantOne := []string{
		"delivery|deliveries_failed|warn|<nil>|<nil>|2|2026-02-10T09:30:00Z",
		"integrity|integrity_missing_hours|warn|i1|Alpha|1|2026-02-10T08:30:00Z",
		"baseline|baseline_changes|info|i1|Alpha|2|2026-02-10T09:40:00Z",
	}
	if len(one.Items) != len(wantOne) {
		t.Fatalf("i1 items = %v, want %v", one.Items, wantOne)
	}
	for i, want := range wantOne {
		if got := attentionItemLine(one.Items[i]); got != want {
			t.Errorf("i1 item[%d] = %s, want %s", i, got, want)
		}
	}
	if one.Baseline.Changes != 2 || one.Baseline.LastChangeAt == nil || !one.Baseline.LastChangeAt.Equal(at(10, 9, 40)) {
		t.Errorf("i1 baseline = %+v", one.Baseline)
	}
	if len(one.MaintenanceActive) != 2 || one.MaintenanceActive[0].Note != "all" ||
		one.MaintenanceActive[1].Note != "one" || one.MaintenanceActive[0].InstanceName != nil {
		t.Errorf("i1 maintenance = %+v, want global and i1", one.MaintenanceActive)
	}

	two := dash(t, s, "24h", "i2").Attention
	wantTwo := []string{
		"delivery|deliveries_failed|warn|<nil>|<nil>|2|2026-02-10T09:30:00Z",
		"integrity|integrity_missing_hours|warn|i2|Beta|1|<nil>",
		"baseline|baseline_changes|info|i2|Beta|1|2026-02-10T09:50:00Z",
	}
	if len(two.Items) != len(wantTwo) {
		t.Fatalf("i2 items = %v, want %v", two.Items, wantTwo)
	}
	for i, want := range wantTwo {
		if got := attentionItemLine(two.Items[i]); got != want {
			t.Errorf("i2 item[%d] = %s, want %s", i, got, want)
		}
	}
}

func TestDashboardAttentionIntegrityExcludesOpenHour(t *testing.T) {
	at := func(h, m int) time.Time { return time.Date(2026, 2, 10, h, m, 0, 0, time.UTC) }
	newStore := func(t *testing.T) *store.Store {
		t.Helper()
		s, _ := openTemp(t)
		if err := s.CreateInstance(context.Background(), store.InstanceRecord{
			ID: "i1", Name: "Alpha", Engine: "sql_server",
		}); err != nil {
			t.Fatalf("create instance: %v", err)
		}
		return s
	}
	insert := func(t *testing.T, s *store.Store, id string, hour, minute int, seq uint64) {
		t.Helper()
		if err := s.Insert(context.Background(), dashEvent(id, "i1", "login", true, "sa", "h", at(hour, minute), seq)); err != nil {
			t.Fatalf("insert %s: %v", id, err)
		}
	}
	assertMissing := func(t *testing.T, s *store.Store, rng string, want int64) {
		t.Helper()
		a := dash(t, s, rng, "").Attention
		if a.Integrity.MissingHours != want {
			t.Errorf("integrity missing_hours = %d, want %d", a.Integrity.MissingHours, want)
		}
		if len(a.Integrity.Instances) != 1 || a.Integrity.Instances[0].MissingHours != want {
			t.Errorf("integrity instances = %+v, want missing %d", a.Integrity.Instances, want)
		}
		found := int64(-1)
		for _, it := range a.Items {
			if it.Code != "integrity_missing_hours" {
				t.Errorf("unexpected item %+v", it)
				continue
			}
			found = it.Count
		}
		if want == 0 {
			if found != -1 {
				t.Errorf("integrity item present with count %d, want none", found)
			}
			return
		}
		if found != want {
			t.Errorf("integrity item count = %d, want %d", found, want)
		}
	}

	t.Run("open hour only", func(t *testing.T) {
		s := newStore(t)
		insert(t, s, "e1", 10, 10, 1)
		assertMissing(t, s, "24h", 0)
	})

	t.Run("range cap not after from", func(t *testing.T) {
		s := newStore(t)
		insert(t, s, "e1", 10, 10, 1)
		assertMissing(t, s, "1h", 0)
	})

	t.Run("closed unsealed hours counted", func(t *testing.T) {
		s := newStore(t)
		insert(t, s, "e1", 7, 10, 1)
		insert(t, s, "e2", 8, 10, 2)
		assertMissing(t, s, "24h", 2)
	})

	t.Run("sealed closed hour not counted", func(t *testing.T) {
		s := newStore(t)
		insert(t, s, "e1", 7, 10, 1)
		inserted, err := s.InsertIntegritySeal(context.Background(), store.IntegritySeal{
			InstanceID: "i1", PeriodStart: at(7, 0), PeriodEnd: at(8, 0), EventCount: 1,
			PrevHash: strings.Repeat("0", 64), Hash: strings.Repeat("a", 64), CreatedAt: at(8, 5),
		})
		if err != nil || !inserted {
			t.Fatalf("insert seal = %v, %v", inserted, err)
		}
		assertMissing(t, s, "24h", 0)
	})

	t.Run("mix closed unsealed and open hour", func(t *testing.T) {
		s := newStore(t)
		insert(t, s, "e1", 9, 10, 1)
		insert(t, s, "e2", 10, 10, 2)
		assertMissing(t, s, "24h", 1)
	})
}

func TestDashboardAttentionEmptyStore(t *testing.T) {
	s, _ := openTemp(t)
	a := dash(t, s, "24h", "").Attention
	if a.Items == nil || len(a.Items) != 0 {
		t.Errorf("items = %#v, want empty non-nil slice", a.Items)
	}
	if a.Integrity.LastSealAt != nil || a.Integrity.MissingHours != 0 ||
		a.Integrity.Instances == nil || len(a.Integrity.Instances) != 0 {
		t.Errorf("integrity = %+v, want empty", a.Integrity)
	}
	if a.Deliveries.Failed != 0 || a.Deliveries.LastFailedAt != nil {
		t.Errorf("deliveries = %+v, want empty", a.Deliveries)
	}
	if a.Baseline.Changes != 0 || a.Baseline.LastChangeAt != nil {
		t.Errorf("baseline = %+v, want empty", a.Baseline)
	}
	if a.MaintenanceActive == nil || len(a.MaintenanceActive) != 0 {
		t.Errorf("maintenance_active = %#v, want empty non-nil slice", a.MaintenanceActive)
	}
}

func TestDashboardExistingFieldsInstanceScope(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	for _, rec := range []store.InstanceRecord{
		{ID: "i1", Name: "Alpha", Engine: "sql_server"},
		{ID: "i2", Name: "Beta", Engine: "sql_server"},
	} {
		if err := s.CreateInstance(ctx, rec); err != nil {
			t.Fatal(err)
		}
	}
	for _, a := range []struct{ id, instance, version string }{
		{"a1", "i1", "1.0"}, {"a2", "i2", "2.0"}, {"a3", "i2", "2.0"},
	} {
		if err := s.UpsertAgent(ctx, a.id, a.instance, a.version, dashNow); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.ReplaceInventory(ctx, "i1", "db", []store.InventoryTable{{SchemaName: "dbo", TableName: "t"}}, dashNow); err != nil {
		t.Fatal(err)
	}
	mkRule := func(name string, filter store.AlarmFilter, groupBy []string) store.AlarmRule {
		t.Helper()
		r, err := s.CreateRule(ctx, store.AlarmRule{Name: name, Filter: filter, GroupBy: groupBy, Threshold: 1,
			WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, dashNow)
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	r1 := mkRule("r1", store.AlarmFilter{Instance: "i1"}, []string{"principal"})
	r2 := mkRule("r2", store.AlarmFilter{Instance: "i2"}, []string{"principal"})
	r3 := mkRule("r3", store.AlarmFilter{}, []string{"principal"})
	r4 := mkRule("r4", store.AlarmFilter{}, []string{"instance_id"})
	open := func(rule string, key string, opened time.Time) store.Incident {
		t.Helper()
		inc, err := s.OpenIncident(ctx, rule, key, 1, opened, opened)
		if err != nil {
			t.Fatal(err)
		}
		return inc
	}
	inc1 := open(r1.ID, `{"principal":"p1"}`, dashNow.Add(-3*time.Minute))
	inc2 := open(r2.ID, `{"principal":"p2"}`, dashNow.Add(-2*time.Minute))
	inc3 := open(r3.ID, `{"principal":"p3"}`, dashNow.Add(-time.Minute))
	inc4 := open(r4.ID, `{"instance_id":"i2"}`, dashNow)
	if err := s.AckIncident(ctx, inc2.ID); err != nil {
		t.Fatal(err)
	}

	all := dash(t, s, "24h", "")
	if all.Fleet.Instances != 2 || len(all.Fleet.Items) != 2 || all.Fleet.AgentsOnline != 3 ||
		all.Incidents.Open != 3 || all.Incidents.Ack != 1 || len(all.Incidents.Latest) != 4 || len(all.Incidents.Recent) != 4 {
		t.Errorf("unscoped fleet=%+v incidents=%+v", all.Fleet, all.Incidents)
	}
	if len(all.AgentsByVersion) != 2 || all.AgentsByVersion[0].Version != "2.0" || all.AgentsByVersion[0].Count != 2 {
		t.Errorf("unscoped agents_by_version = %+v", all.AgentsByVersion)
	}
	if len(all.InstancesWithoutInventory) != 1 || all.InstancesWithoutInventory[0].ID != "i2" {
		t.Errorf("unscoped instances_without_inventory = %+v", all.InstancesWithoutInventory)
	}

	one := dash(t, s, "24h", "i1")
	if one.Fleet.Instances != 1 || len(one.Fleet.Items) != 1 || one.Fleet.Items[0].ID != "i1" ||
		one.Fleet.AgentsOnline != 1 || one.Fleet.AgentsOffline != 0 || one.Fleet.InstancesWithoutAgent != 0 {
		t.Errorf("i1 fleet = %+v", one.Fleet)
	}
	if one.Incidents.Open != 2 || one.Incidents.Ack != 0 || len(one.Incidents.Latest) != 2 || len(one.Incidents.Recent) != 2 {
		t.Errorf("i1 incidents = %+v, want inc1 and global inc3", one.Incidents)
	}
	for _, inc := range append(append([]store.Incident{}, one.Incidents.Latest...), one.Incidents.Recent...) {
		if inc.ID != inc1.ID && inc.ID != inc3.ID {
			t.Errorf("i1 incidents includes %s, want only inc1/inc3", inc.ID)
		}
	}
	if len(one.AgentsByVersion) != 1 || one.AgentsByVersion[0].Version != "1.0" || one.AgentsByVersion[0].Count != 1 {
		t.Errorf("i1 agents_by_version = %+v", one.AgentsByVersion)
	}
	if len(one.InstancesWithoutInventory) != 0 {
		t.Errorf("i1 instances_without_inventory = %+v, want none", one.InstancesWithoutInventory)
	}

	two := dash(t, s, "24h", "i2")
	if two.Fleet.Instances != 1 || len(two.Fleet.Items) != 1 || two.Fleet.Items[0].ID != "i2" ||
		two.Fleet.AgentsOnline != 2 || two.Fleet.AgentsOffline != 0 || len(two.AgentsByVersion) != 1 ||
		two.AgentsByVersion[0].Version != "2.0" || two.AgentsByVersion[0].Count != 2 {
		t.Errorf("i2 fleet=%+v versions=%+v", two.Fleet, two.AgentsByVersion)
	}
	if len(two.InstancesWithoutInventory) != 1 || two.InstancesWithoutInventory[0].ID != "i2" {
		t.Errorf("i2 instances_without_inventory = %+v", two.InstancesWithoutInventory)
	}
	if two.Incidents.Open != 2 || two.Incidents.Ack != 1 || len(two.Incidents.Latest) != 3 || len(two.Incidents.Recent) != 3 {
		t.Errorf("i2 incidents = %+v, want inc2, inc4 and global inc3", two.Incidents)
	}
	for _, inc := range append(append([]store.Incident{}, two.Incidents.Latest...), two.Incidents.Recent...) {
		if inc.ID != inc2.ID && inc.ID != inc3.ID && inc.ID != inc4.ID {
			t.Errorf("i2 incidents includes %s, want only inc2/inc3/inc4", inc.ID)
		}
	}
}
