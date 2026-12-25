package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

type attentionItemBody struct {
	Kind         string  `json:"kind"`
	Code         string  `json:"code"`
	Severity     string  `json:"severity"`
	InstanceID   *string `json:"instance_id"`
	InstanceName *string `json:"instance_name"`
	Count        int64   `json:"count"`
	LastAt       *string `json:"last_at"`
}

type attentionIntegrityInstanceBody struct {
	InstanceID   string  `json:"instance_id"`
	Name         string  `json:"name"`
	LastSealAt   *string `json:"last_seal_at"`
	MissingHours int64   `json:"missing_hours"`
	Valid        *bool   `json:"valid"`
}

type attentionResponseBody struct {
	Items     []attentionItemBody `json:"items"`
	Integrity struct {
		LastSealAt   *string                          `json:"last_seal_at"`
		MissingHours int64                            `json:"missing_hours"`
		Instances    []attentionIntegrityInstanceBody `json:"instances"`
	} `json:"integrity"`
	Deliveries struct {
		Failed       int64   `json:"failed"`
		LastFailedAt *string `json:"last_failed_at"`
	} `json:"deliveries"`
	Baseline struct {
		Changes      int64   `json:"changes"`
		LastChangeAt *string `json:"last_change_at"`
	} `json:"baseline"`
	MaintenanceActive []struct {
		ID           string  `json:"id"`
		InstanceID   *string `json:"instance_id"`
		InstanceName *string `json:"instance_name"`
		StartsAt     string  `json:"starts_at"`
		EndsAt       string  `json:"ends_at"`
		Note         string  `json:"note"`
	} `json:"maintenance_active"`
}

type attentionDashboardBody struct {
	Attention attentionResponseBody `json:"attention"`
}

func ptrValue(p *string) string {
	if p == nil {
		return "<nil>"
	}
	return *p
}

func apiAttentionItemLine(it attentionItemBody) string {
	last := "<nil>"
	if it.LastAt != nil {
		last = *it.LastAt
	}
	return fmt.Sprintf("%s|%s|%s|%s|%s|%d|%s", it.Kind, it.Code, it.Severity,
		ptrValue(it.InstanceID), ptrValue(it.InstanceName), it.Count, last)
}

func createNamedInstance(t *testing.T, st *store.Store, id, name string) {
	t.Helper()
	if err := st.CreateInstance(context.Background(), store.InstanceRecord{
		ID: id, Name: name, Engine: "sql_server",
	}); err != nil {
		t.Fatalf("create instance %s: %v", id, err)
	}
}

func TestDashboardAttentionEmptyStoreShape(t *testing.T) {
	h, _ := newTestHandler(t)
	w := alarmReq(h, "GET", "/api/dashboard", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(w.Body.Bytes(), &raw); err != nil {
		t.Fatalf("decode %s: %v", w.Body, err)
	}
	if len(raw["attention"]) == 0 {
		t.Fatal("attention key missing")
	}
	var att map[string]json.RawMessage
	if err := json.Unmarshal(raw["attention"], &att); err != nil {
		t.Fatalf("decode attention %s: %v", raw["attention"], err)
	}
	for _, key := range []string{"items", "integrity", "deliveries", "baseline", "maintenance_active"} {
		if _, ok := att[key]; !ok {
			t.Errorf("attention.%s missing from %s", key, raw["attention"])
		}
	}
	if string(att["items"]) != "[]" {
		t.Errorf("attention.items = %s, want []", att["items"])
	}
	if string(att["maintenance_active"]) != "[]" {
		t.Errorf("attention.maintenance_active = %s, want []", att["maintenance_active"])
	}
	var integ map[string]json.RawMessage
	if err := json.Unmarshal(att["integrity"], &integ); err != nil {
		t.Fatalf("decode integrity %s: %v", att["integrity"], err)
	}
	if string(integ["last_seal_at"]) != "null" || string(integ["missing_hours"]) != "0" || string(integ["instances"]) != "[]" {
		t.Errorf("attention.integrity = %s", att["integrity"])
	}
	var del map[string]json.RawMessage
	if err := json.Unmarshal(att["deliveries"], &del); err != nil {
		t.Fatalf("decode deliveries %s: %v", att["deliveries"], err)
	}
	if string(del["failed"]) != "0" || string(del["last_failed_at"]) != "null" {
		t.Errorf("attention.deliveries = %s", att["deliveries"])
	}
	var base map[string]json.RawMessage
	if err := json.Unmarshal(att["baseline"], &base); err != nil {
		t.Fatalf("decode baseline %s: %v", att["baseline"], err)
	}
	if string(base["changes"]) != "0" || string(base["last_change_at"]) != "null" {
		t.Errorf("attention.baseline = %s", att["baseline"])
	}
}

func TestDashboardAttentionAgentHealthCodesOrderScope(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	for _, in := range []struct{ id, name string }{
		{"i1", "Alpha"}, {"i2", "Beta"}, {"i3", "Gamma"}, {"i4", "Delta"}, {"i5", "Epsilon"},
	} {
		createNamedInstance(t, st, in.id, in.name)
	}
	for _, a := range []struct {
		agent, instance string
		seen            time.Time
	}{
		{"ag1", "i1", now.Add(-10 * time.Minute)},
		{"ag2", "i2", now},
		{"ag3", "i3", now},
		{"ag4", "i4", now},
		{"ag5", "i5", now},
	} {
		if err := st.UpsertAgent(ctx, a.agent, a.instance, "1.0", a.seen); err != nil {
			t.Fatalf("upsert %s: %v", a.agent, err)
		}
	}
	audit := func(path string) store.AuditHealth {
		return store.AuditHealth{Path: path, Enabled: boolp(true), StatusDesc: strp("STARTED")}
	}
	readErr := audit("p2")
	readErrCode := int32(5)
	readErr.LastErrorCode = &readErrCode
	readErr.LastErrorMessage = strp("boom")
	degraded := audit("p3")
	degraded.DegradedMessage = strp("2 de 5 reglas aplican")
	risk := audit("p4")
	risk.OldestFileUnixMs = i64(now.Add(-10 * time.Hour).UnixMilli())
	risk.NewestEventAt = timePtr(now.Add(-6 * time.Hour))
	exceeded := audit("p5")
	exceeded.OldestFileUnixMs = i64(now.Add(-10 * time.Hour).UnixMilli())
	exceeded.NewestEventAt = timePtr(now.Add(-10 * time.Hour))
	for _, item := range []struct {
		agent string
		audit store.AuditHealth
		at    time.Time
	}{
		{"ag2", readErr, now.Add(-5 * time.Minute)},
		{"ag3", degraded, now.Add(-3 * time.Minute)},
		{"ag4", risk, now.Add(-2 * time.Minute)},
		{"ag5", exceeded, now.Add(-1 * time.Minute)},
	} {
		if err := st.ReplaceAgentAuditHealth(ctx, item.agent, []store.AuditHealth{item.audit}, item.at); err != nil {
			t.Fatalf("replace audit health %s: %v", item.agent, err)
		}
	}

	w := alarmReq(h, "GET", "/api/dashboard?range=24h", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := decode[attentionDashboardBody](t, w)
	want := []string{
		"agent|coverage_exceeded|critical|i5|Epsilon|1|2026-02-10T10:29:00Z",
		"agent|audit_error|critical|i2|Beta|1|2026-02-10T10:25:00Z",
		"agent|agent_offline|critical|i1|Alpha|1|2026-02-10T10:20:00Z",
		"agent|coverage_at_risk|warn|i4|Delta|1|2026-02-10T10:28:00Z",
		"agent|exclusions_degraded|warn|i3|Gamma|1|2026-02-10T10:27:00Z",
	}
	if len(body.Attention.Items) != len(want) {
		t.Fatalf("items = %+v, want %d", body.Attention.Items, len(want))
	}
	for i, w := range want {
		if got := apiAttentionItemLine(body.Attention.Items[i]); got != w {
			t.Errorf("item[%d] = %s, want %s", i, got, w)
		}
	}

	scoped := decode[attentionDashboardBody](t, alarmReq(h, "GET", "/api/dashboard?range=24h&instance=i2", ""))
	if len(scoped.Attention.Items) != 1 {
		t.Fatalf("i2 items = %+v, want only audit_error", scoped.Attention.Items)
	}
	if got := apiAttentionItemLine(scoped.Attention.Items[0]); got != "agent|audit_error|critical|i2|Beta|1|2026-02-10T10:25:00Z" {
		t.Errorf("i2 item = %s", got)
	}
}

func timePtr(t time.Time) *time.Time { return &t }

func TestDashboardAttentionIntegrityDeliveriesBaselineMaintenance(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	for _, in := range []struct{ id, name string }{
		{"i1", "Alpha"}, {"i2", "Beta"}, {"i3", "Gamma"},
	} {
		createNamedInstance(t, st, in.id, in.name)
	}
	// i1: one sealed hour, then tampered, so verify reports one mismatch.
	e1 := fileEvent("e1", "i1", "a.sqlaudit", time.Date(2026, 2, 10, 8, 10, 0, 0, time.UTC), 1)
	if err := st.Insert(ctx, e1); err != nil {
		t.Fatal(err)
	}
	if w := alarmReq(h, "POST", "/api/integrity/seal", `{"instance_id":"i1"}`); w.Code != http.StatusOK {
		t.Fatalf("seal = %d %s", w.Code, w.Body)
	}
	e2 := fileEvent("e2", "i1", "a.sqlaudit", time.Date(2026, 2, 10, 8, 20, 0, 0, time.UTC), 2)
	if err := st.Insert(ctx, e2); err != nil {
		t.Fatal(err)
	}
	// i2: one unsealed hour in range; i3: no events.
	e3 := fileEvent("e3", "i2", "b.sqlaudit", time.Date(2026, 2, 10, 7, 10, 0, 0, time.UTC), 1)
	if err := st.Insert(ctx, e3); err != nil {
		t.Fatal(err)
	}

	for _, d := range []store.NotificationDelivery{
		{ID: "f1", Source: store.DeliverySourceAlarm, SourceID: "x1", Status: store.DeliveryFailed, CreatedAt: now.Add(-3 * time.Hour)},
		{ID: "f2", Source: store.DeliverySourceReport, SourceID: "x2", Status: store.DeliveryFailed, CreatedAt: now.Add(-time.Hour)},
		{ID: "s1", Source: store.DeliverySourceHealth, SourceID: "x3", Status: store.DeliverySent, CreatedAt: now.Add(-2 * time.Hour)},
		{ID: "old", Source: store.DeliverySourceTest, SourceID: "x4", Status: store.DeliveryFailed, CreatedAt: time.Date(2026, 2, 9, 10, 0, 0, 0, time.UTC)},
	} {
		if err := st.RecordNotificationDelivery(ctx, d); err != nil {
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
	if _, err := st.ReplaceBaseline(ctx, "i1", snapshot(map[string]string{"a": "1", "b": "1"}), now.Add(-10*time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ReplaceBaseline(ctx, "i1", snapshot(map[string]string{"a": "2", "b": "2"}), now.Add(-2*time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ReplaceBaseline(ctx, "i2", snapshot(map[string]string{"x": "1"}), now.Add(-10*time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ReplaceBaseline(ctx, "i2", snapshot(map[string]string{"x": "2"}), now.Add(-30*time.Minute)); err != nil {
		t.Fatal(err)
	}

	i1, i2 := "i1", "i2"
	globalWin, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		StartsAt: now.Add(-30 * time.Minute), EndsAt: now.Add(30 * time.Minute), Note: "global",
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	i1Win, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		InstanceID: &i1, StartsAt: now.Add(-time.Hour), EndsAt: now.Add(time.Hour), Note: "i1",
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	i2Win, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		InstanceID: &i2, StartsAt: now.Add(-2 * time.Hour), EndsAt: now.Add(2 * time.Hour), Note: "i2",
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		StartsAt: now.Add(-3 * time.Hour), EndsAt: now.Add(-time.Hour), Note: "expired",
	}, now); err != nil {
		t.Fatal(err)
	}

	w := alarmReq(h, "GET", "/api/dashboard?range=24h", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	all := decode[attentionDashboardBody](t, w).Attention
	wantItems := []string{
		"integrity|integrity_invalid|critical|i1|Alpha|1|2026-02-10T10:30:00Z",
		"delivery|deliveries_failed|warn|<nil>|<nil>|2|2026-02-10T09:30:00Z",
		"integrity|integrity_missing_hours|warn|i2|Beta|1|<nil>",
		"baseline|baseline_changes|info|<nil>|<nil>|3|2026-02-10T10:00:00Z",
	}
	if len(all.Items) != len(wantItems) {
		t.Fatalf("items = %+v, want %d", all.Items, len(wantItems))
	}
	for i, want := range wantItems {
		if got := apiAttentionItemLine(all.Items[i]); got != want {
			t.Errorf("item[%d] = %s, want %s", i, got, want)
		}
	}
	if all.Integrity.LastSealAt == nil || *all.Integrity.LastSealAt != "2026-02-10T10:30:00Z" || all.Integrity.MissingHours != 1 {
		t.Errorf("integrity summary = %+v", all.Integrity)
	}
	if len(all.Integrity.Instances) != 3 {
		t.Fatalf("integrity instances = %+v", all.Integrity.Instances)
	}
	wantInstances := []struct {
		id, name string
		last     *string
		missing  int64
		valid    bool
	}{
		{"i1", "Alpha", strPtr("2026-02-10T10:30:00Z"), 0, false},
		{"i2", "Beta", nil, 1, true},
		{"i3", "Gamma", nil, 0, true},
	}
	for i, want := range wantInstances {
		got := all.Integrity.Instances[i]
		if got.InstanceID != want.id || got.Name != want.name || got.MissingHours != want.missing ||
			ptrValue(got.LastSealAt) != ptrValue(want.last) || got.Valid == nil || *got.Valid != want.valid {
			t.Errorf("integrity instance[%d] = %+v, want %+v", i, got, want)
		}
	}
	if all.Deliveries.Failed != 2 || ptrValue(all.Deliveries.LastFailedAt) != "2026-02-10T09:30:00Z" {
		t.Errorf("deliveries = %+v", all.Deliveries)
	}
	if all.Baseline.Changes != 3 || ptrValue(all.Baseline.LastChangeAt) != "2026-02-10T10:00:00Z" {
		t.Errorf("baseline = %+v", all.Baseline)
	}
	if len(all.MaintenanceActive) != 3 {
		t.Fatalf("maintenance = %+v, want 3 active", all.MaintenanceActive)
	}
	wantMaintenance := []struct {
		id       string
		instance *string
		name     *string
		note     string
	}{
		{globalWin.ID, nil, nil, "global"},
		{i1Win.ID, &i1, strPtr("Alpha"), "i1"},
		{i2Win.ID, &i2, strPtr("Beta"), "i2"},
	}
	for i, want := range wantMaintenance {
		got := all.MaintenanceActive[i]
		if got.ID != want.id || ptrValue(got.InstanceID) != ptrValue(want.instance) ||
			ptrValue(got.InstanceName) != ptrValue(want.name) || got.Note != want.note ||
			got.StartsAt == "" || got.EndsAt == "" {
			t.Errorf("maintenance[%d] = %+v, want %+v", i, got, want)
		}
	}

	// Filtered to i1: integrity, baseline and maintenance are scoped; the
	// global failed-deliveries item and global maintenance window stay.
	one := decode[attentionDashboardBody](t, alarmReq(h, "GET", "/api/dashboard?range=24h&instance=i1", "")).Attention
	wantOne := []string{
		"integrity|integrity_invalid|critical|i1|Alpha|1|2026-02-10T10:30:00Z",
		"delivery|deliveries_failed|warn|<nil>|<nil>|2|2026-02-10T09:30:00Z",
		"baseline|baseline_changes|info|i1|Alpha|2|2026-02-10T08:30:00Z",
	}
	if len(one.Items) != len(wantOne) {
		t.Fatalf("i1 items = %+v, want %v", one.Items, wantOne)
	}
	for i, want := range wantOne {
		if got := apiAttentionItemLine(one.Items[i]); got != want {
			t.Errorf("i1 item[%d] = %s, want %s", i, got, want)
		}
	}
	if len(one.Integrity.Instances) != 1 || one.Integrity.Instances[0].InstanceID != "i1" ||
		one.Integrity.MissingHours != 0 || one.Baseline.Changes != 2 ||
		ptrValue(one.Baseline.LastChangeAt) != "2026-02-10T08:30:00Z" {
		t.Errorf("i1 attention = %+v", one)
	}
	if len(one.MaintenanceActive) != 2 || one.MaintenanceActive[0].ID != globalWin.ID ||
		one.MaintenanceActive[1].ID != i1Win.ID {
		t.Errorf("i1 maintenance = %+v, want global then i1", one.MaintenanceActive)
	}

	two := decode[attentionDashboardBody](t, alarmReq(h, "GET", "/api/dashboard?range=24h&instance=i2", "")).Attention
	wantTwo := []string{
		"delivery|deliveries_failed|warn|<nil>|<nil>|2|2026-02-10T09:30:00Z",
		"integrity|integrity_missing_hours|warn|i2|Beta|1|<nil>",
		"baseline|baseline_changes|info|i2|Beta|1|2026-02-10T10:00:00Z",
	}
	if len(two.Items) != len(wantTwo) {
		t.Fatalf("i2 items = %+v, want %v", two.Items, wantTwo)
	}
	for i, want := range wantTwo {
		if got := apiAttentionItemLine(two.Items[i]); got != want {
			t.Errorf("i2 item[%d] = %s, want %s", i, got, want)
		}
	}
	if len(two.MaintenanceActive) != 2 || two.MaintenanceActive[0].ID != globalWin.ID ||
		two.MaintenanceActive[1].ID != i2Win.ID {
		t.Errorf("i2 maintenance = %+v, want global then i2", two.MaintenanceActive)
	}
}

func TestDashboardAttentionItemsLimit50(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	for i := 1; i <= 55; i++ {
		id := fmt.Sprintf("i%02d", i)
		createNamedInstance(t, st, id, id)
		e := fileEvent(fmt.Sprintf("e%02d", i), id, "a.sqlaudit", time.Date(2026, 2, 10, 9, 10, 0, 0, time.UTC), 1)
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", id, err)
		}
	}
	body := decode[attentionDashboardBody](t, alarmReq(h, "GET", "/api/dashboard?range=24h", "")).Attention
	if len(body.Items) != 50 {
		t.Fatalf("items len = %d, want 50", len(body.Items))
	}
	if body.Items[0].InstanceID == nil || *body.Items[0].InstanceID != "i01" ||
		body.Items[49].InstanceID == nil || *body.Items[49].InstanceID != "i50" {
		t.Errorf("first/last = %+v / %+v, want i01..i50", body.Items[0], body.Items[49])
	}
}

func TestDashboardExistingFieldsInstanceScope(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	createNamedInstance(t, st, "i1", "Alpha")
	createNamedInstance(t, st, "i2", "Beta")
	for _, a := range []struct {
		id, instance string
		seen         time.Time
	}{
		{"a1", "i1", now}, {"a2", "i2", now}, {"a3", "i2", now.Add(-10 * time.Minute)},
	} {
		if err := st.UpsertAgent(ctx, a.id, a.instance, map[string]string{"a1": "1.0", "a2": "2.0", "a3": "2.0"}[a.id], a.seen); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.ReplaceInventory(ctx, "i1", "db", []store.InventoryTable{{SchemaName: "dbo", TableName: "t"}}, now); err != nil {
		t.Fatal(err)
	}
	mkRule := func(name string, filter store.AlarmFilter, groupBy []string) store.AlarmRule {
		t.Helper()
		r, err := st.CreateRule(ctx, store.AlarmRule{Name: name, Filter: filter, GroupBy: groupBy, Threshold: 1,
			WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	r1 := mkRule("r1", store.AlarmFilter{Instance: "i1"}, []string{"principal"})
	r2 := mkRule("r2", store.AlarmFilter{Instance: "i2"}, []string{"principal"})
	r3 := mkRule("r3", store.AlarmFilter{}, []string{"principal"})
	r4 := mkRule("r4", store.AlarmFilter{}, []string{"instance_id"})
	open := func(rule, key string, at time.Time) store.Incident {
		t.Helper()
		inc, err := st.OpenIncident(ctx, rule, key, 1, at, at)
		if err != nil {
			t.Fatal(err)
		}
		return inc
	}
	inc1 := open(r1.ID, `{"principal":"p1"}`, now.Add(-3*time.Minute))
	inc2 := open(r2.ID, `{"principal":"p2"}`, now.Add(-2*time.Minute))
	inc3 := open(r3.ID, `{"principal":"p3"}`, now.Add(-time.Minute))
	inc4 := open(r4.ID, `{"instance_id":"i2"}`, now)
	if err := st.AckIncident(ctx, inc2.ID); err != nil {
		t.Fatal(err)
	}

	type scopeBody struct {
		Fleet struct {
			Instances             int              `json:"instances"`
			AgentsOnline          int              `json:"agents_online"`
			AgentsOffline         int              `json:"agents_offline"`
			InstancesWithoutAgent int              `json:"instances_without_agent"`
			Items                 []map[string]any `json:"items"`
		} `json:"fleet"`
		Incidents struct {
			Open   int              `json:"open"`
			Ack    int              `json:"ack"`
			Latest []map[string]any `json:"latest"`
		} `json:"incidents"`
		RecentIncidents []struct {
			ID string `json:"id"`
		} `json:"recent_incidents"`
		AgentsByVersion []struct {
			Version string `json:"version"`
			Count   int64  `json:"count"`
		} `json:"agents_by_version"`
		InstancesWithoutInventory []struct {
			InstanceID string `json:"instance_id"`
		} `json:"instances_without_inventory"`
	}
	getScope := func(target string) scopeBody {
		t.Helper()
		w := alarmReq(h, "GET", target, "")
		if w.Code != http.StatusOK {
			t.Fatalf("%s = %d %s", target, w.Code, w.Body)
		}
		return decode[scopeBody](t, w)
	}
	all := getScope("/api/dashboard")
	if all.Fleet.Instances != 2 || len(all.Fleet.Items) != 2 || all.Fleet.AgentsOnline != 2 || all.Fleet.AgentsOffline != 1 ||
		all.Incidents.Open != 3 || all.Incidents.Ack != 1 || len(all.Incidents.Latest) != 4 || len(all.RecentIncidents) != 4 ||
		len(all.AgentsByVersion) != 2 || len(all.InstancesWithoutInventory) != 1 {
		t.Errorf("unscoped body = %+v", all)
	}

	one := getScope("/api/dashboard?instance=i1")
	if one.Fleet.Instances != 1 || len(one.Fleet.Items) != 1 || one.Fleet.Items[0]["id"] != "i1" ||
		one.Fleet.AgentsOnline != 1 || one.Fleet.AgentsOffline != 0 || one.Fleet.InstancesWithoutAgent != 0 {
		t.Errorf("i1 fleet = %+v", one.Fleet)
	}
	if one.Incidents.Open != 2 || one.Incidents.Ack != 0 || len(one.Incidents.Latest) != 2 || len(one.RecentIncidents) != 2 {
		t.Errorf("i1 incidents = %+v recent=%+v", one.Incidents, one.RecentIncidents)
	}
	for _, raw := range one.Incidents.Latest {
		id, _ := raw["id"].(string)
		if id != inc1.ID && id != inc3.ID {
			t.Errorf("i1 latest includes %s", id)
		}
	}
	for _, ri := range one.RecentIncidents {
		if ri.ID != inc1.ID && ri.ID != inc3.ID {
			t.Errorf("i1 recent includes %s", ri.ID)
		}
	}
	if len(one.AgentsByVersion) != 1 || one.AgentsByVersion[0].Version != "1.0" || one.AgentsByVersion[0].Count != 1 {
		t.Errorf("i1 agents_by_version = %+v", one.AgentsByVersion)
	}
	if len(one.InstancesWithoutInventory) != 0 {
		t.Errorf("i1 instances_without_inventory = %+v", one.InstancesWithoutInventory)
	}

	two := getScope("/api/dashboard?instance=i2")
	if two.Fleet.Instances != 1 || len(two.Fleet.Items) != 1 || two.Fleet.Items[0]["id"] != "i2" ||
		two.Fleet.AgentsOnline != 1 || two.Fleet.AgentsOffline != 1 {
		t.Errorf("i2 fleet = %+v", two.Fleet)
	}
	if two.Incidents.Open != 2 || two.Incidents.Ack != 1 || len(two.Incidents.Latest) != 3 || len(two.RecentIncidents) != 3 {
		t.Errorf("i2 incidents = %+v recent=%+v", two.Incidents, two.RecentIncidents)
	}
	for _, ri := range two.RecentIncidents {
		if ri.ID != inc2.ID && ri.ID != inc3.ID && ri.ID != inc4.ID {
			t.Errorf("i2 recent includes %s", ri.ID)
		}
	}
	if len(two.AgentsByVersion) != 1 || two.AgentsByVersion[0].Version != "2.0" || two.AgentsByVersion[0].Count != 2 {
		t.Errorf("i2 agents_by_version = %+v", two.AgentsByVersion)
	}
	if len(two.InstancesWithoutInventory) != 1 || two.InstancesWithoutInventory[0].InstanceID != "i2" {
		t.Errorf("i2 instances_without_inventory = %+v", two.InstancesWithoutInventory)
	}
}
