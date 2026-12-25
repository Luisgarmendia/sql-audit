package api_test

import (
	"context"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestDashboardAttentionIntegrityMismatchesMatchVerify(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	createNamedInstance(t, st, "i1", "Alpha")
	createNamedInstance(t, st, "i2", "Beta")

	hour07 := func(min int) time.Time { return time.Date(2026, 2, 10, 7, min, 0, 0, time.UTC) }
	hour08 := func(min int) time.Time { return time.Date(2026, 2, 10, 8, min, 0, 0, time.UTC) }
	for _, e := range []store.Event{
		fileEvent("e1", "i1", "a.sqlaudit", hour07(10), 1),
		fileEvent("e2", "i1", "a.sqlaudit", hour07(20), 2),
		fileEvent("e3", "i1", "a.sqlaudit", hour08(10), 3),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	if w := alarmReq(h, "POST", "/api/integrity/seal", `{"instance_id":"i1"}`); w.Code != http.StatusOK {
		t.Fatalf("seal = %d %s", w.Code, w.Body)
	}
	// Two events added after sealing, one in each sealed hour.
	for _, e := range []store.Event{
		fileEvent("e4", "i1", "a.sqlaudit", hour07(30), 4),
		fileEvent("e5", "i1", "a.sqlaudit", hour08(20), 5),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	// i2 has one unsealed hour in range.
	if err := st.Insert(ctx, fileEvent("e6", "i2", "b.sqlaudit", time.Date(2026, 2, 10, 9, 10, 0, 0, time.UTC), 1)); err != nil {
		t.Fatal(err)
	}

	w := alarmReq(h, "GET", "/api/dashboard?range=24h", "")
	if w.Code != http.StatusOK {
		t.Fatalf("dashboard = %d %s", w.Code, w.Body)
	}
	dash := decode[struct {
		Range struct {
			From string `json:"from"`
			To   string `json:"to"`
		} `json:"range"`
		Attention attentionResponseBody `json:"attention"`
	}](t, w)
	if dash.Range.From == "" || dash.Range.To == "" {
		t.Fatalf("range = %+v", dash.Range)
	}
	vw := alarmReq(h, "GET", "/api/integrity/verify?instance_id=i1&from="+dash.Range.From+"&to="+dash.Range.To, "")
	if vw.Code != http.StatusOK {
		t.Fatalf("verify = %d %s", vw.Code, vw.Body)
	}
	verified := decode[struct {
		Valid      bool             `json:"valid"`
		Checked    int              `json:"checked"`
		Mismatches []map[string]any `json:"mismatches"`
	}](t, vw)
	if verified.Valid || len(verified.Mismatches) != 2 {
		t.Fatalf("verify = %+v, want invalid with 2 mismatches", verified)
	}

	att := dash.Attention
	if len(att.Integrity.Instances) != 2 {
		t.Fatalf("integrity instances = %+v, want i1 and i2", att.Integrity.Instances)
	}
	if att.Integrity.Instances[0].InstanceID != "i1" || att.Integrity.Instances[0].Valid == nil ||
		*att.Integrity.Instances[0].Valid != verified.Valid {
		t.Errorf("i1 integrity = %+v, want valid %v", att.Integrity.Instances[0], verified.Valid)
	}
	if att.Integrity.Instances[1].InstanceID != "i2" || att.Integrity.Instances[1].MissingHours != 1 {
		t.Errorf("i2 integrity = %+v, want missing_hours 1", att.Integrity.Instances[1])
	}
	var invalid *attentionItemBody
	for i := range att.Items {
		if att.Items[i].Code == "integrity_invalid" && att.Items[i].InstanceID != nil && *att.Items[i].InstanceID == "i1" {
			invalid = &att.Items[i]
			break
		}
	}
	if invalid == nil {
		t.Fatalf("items = %+v, want integrity_invalid for i1", att.Items)
	}
	if invalid.Severity != "critical" || invalid.Count != int64(len(verified.Mismatches)) || invalid.LastAt == nil {
		t.Errorf("integrity_invalid = %+v, want critical count %d with last_at", *invalid, len(verified.Mismatches))
	}
}

func TestDashboardAttentionDeliveryRangeBoundaries(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	from := time.Date(2026, 2, 9, 11, 0, 0, 0, time.UTC)
	to := time.Date(2026, 2, 10, 11, 0, 0, 0, time.UTC)
	for _, d := range []store.NotificationDelivery{
		{ID: "at-from", Source: store.DeliverySourceAlarm, SourceID: "x1", Status: store.DeliveryFailed, CreatedAt: from},
		{ID: "at-to", Source: store.DeliverySourceAlarm, SourceID: "x2", Status: store.DeliveryFailed, CreatedAt: to},
		{ID: "sent", Source: store.DeliverySourceHealth, SourceID: "x3", Status: store.DeliverySent, CreatedAt: from.Add(time.Minute)},
	} {
		if err := st.RecordNotificationDelivery(ctx, d); err != nil {
			t.Fatalf("record %s: %v", d.ID, err)
		}
	}
	body := decode[attentionDashboardBody](t, alarmReq(h, "GET", "/api/dashboard?range=24h", "")).Attention
	if body.Deliveries.Failed != 1 {
		t.Errorf("deliveries.failed = %d, want 1 (exactly from counted, exactly to excluded)", body.Deliveries.Failed)
	}
	if body.Deliveries.LastFailedAt == nil || *body.Deliveries.LastFailedAt != "2026-02-09T11:00:00Z" {
		t.Errorf("deliveries.last_failed_at = %v, want %s", body.Deliveries.LastFailedAt, "2026-02-09T11:00:00Z")
	}
	var item *attentionItemBody
	for i := range body.Items {
		if body.Items[i].Code == "deliveries_failed" {
			item = &body.Items[i]
			break
		}
	}
	if item == nil || item.Count != 1 || item.InstanceID != nil || item.InstanceName != nil {
		t.Errorf("deliveries_failed item = %+v, want count 1 with null instance", item)
	}
}

func TestDashboardAttentionMaintenanceBoundariesAndScope(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	createNamedInstance(t, st, "i1", "Alpha")
	i1 := "i1"
	// Created first, active because starts_at == now.
	globalWin, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		StartsAt: now, EndsAt: now.Add(time.Hour), Note: "global",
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
	// Active condition is starts_at <= now < ends_at: ending at now is inactive.
	ended, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		InstanceID: &i1, StartsAt: now.Add(-2 * time.Hour), EndsAt: now, Note: "ended",
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	future, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		StartsAt: now.Add(time.Hour), EndsAt: now.Add(2 * time.Hour), Note: "future",
	}, now)
	if err != nil {
		t.Fatal(err)
	}

	all := decode[attentionDashboardBody](t, alarmReq(h, "GET", "/api/dashboard?range=24h", "")).Attention
	if len(all.MaintenanceActive) != 2 {
		t.Fatalf("maintenance_active = %+v, want global and i1", all.MaintenanceActive)
	}
	for _, w := range all.MaintenanceActive {
		if w.ID == ended.ID || w.ID == future.ID {
			t.Errorf("inactive window %s (%s) listed as active", w.ID, w.Note)
		}
	}

	one := decode[attentionDashboardBody](t, alarmReq(h, "GET", "/api/dashboard?range=24h&instance=i1", "")).Attention
	if len(one.MaintenanceActive) != 2 {
		t.Fatalf("i1 maintenance_active = %+v, want global and i1", one.MaintenanceActive)
	}
	if one.MaintenanceActive[0].ID != globalWin.ID || one.MaintenanceActive[0].InstanceID != nil ||
		one.MaintenanceActive[0].InstanceName != nil {
		t.Errorf("maintenance[0] = %+v, want global with null instance_id/name", one.MaintenanceActive[0])
	}
	if one.MaintenanceActive[1].ID != i1Win.ID || ptrValue(one.MaintenanceActive[1].InstanceID) != "i1" ||
		ptrValue(one.MaintenanceActive[1].InstanceName) != "Alpha" {
		t.Errorf("maintenance[1] = %+v, want i1 Alpha", one.MaintenanceActive[1])
	}
}

func TestDashboardAttentionUnknownInstanceScope(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 2, 10, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	createNamedInstance(t, st, "i1", "Alpha")
	i1 := "i1"
	globalWin, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		StartsAt: now.Add(-time.Hour), EndsAt: now.Add(time.Hour), Note: "global",
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		InstanceID: &i1, StartsAt: now.Add(-time.Hour), EndsAt: now.Add(time.Hour), Note: "i1",
	}, now); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordNotificationDelivery(ctx, store.NotificationDelivery{
		ID: "f1", Source: store.DeliverySourceAlarm, SourceID: "x1", Status: store.DeliveryFailed,
		CreatedAt: now.Add(-time.Hour),
	}); err != nil {
		t.Fatal(err)
	}

	w := alarmReq(h, "GET", "/api/dashboard?range=24h&instance=nope", "")
	if w.Code != http.StatusOK {
		t.Fatalf("dashboard = %d %s", w.Code, w.Body)
	}
	body := decode[struct {
		Fleet struct {
			Instances int `json:"instances"`
		} `json:"fleet"`
		Attention attentionResponseBody `json:"attention"`
	}](t, w)
	if body.Attention.Integrity.Instances == nil || len(body.Attention.Integrity.Instances) != 0 {
		t.Errorf("integrity.instances = %#v, want non-nil []", body.Attention.Integrity.Instances)
	}
	if body.Fleet.Instances != 0 {
		t.Errorf("fleet.instances = %d, want 0", body.Fleet.Instances)
	}
	if len(body.Attention.MaintenanceActive) != 1 || body.Attention.MaintenanceActive[0].ID != globalWin.ID ||
		body.Attention.MaintenanceActive[0].InstanceID != nil {
		t.Errorf("maintenance_active = %+v, want only global window", body.Attention.MaintenanceActive)
	}
	if body.Attention.Deliveries.Failed != 1 {
		t.Errorf("deliveries.failed = %d, want 1 (global delivery still counted)", body.Attention.Deliveries.Failed)
	}
	var item *attentionItemBody
	for i := range body.Attention.Items {
		if body.Attention.Items[i].Code == "deliveries_failed" {
			item = &body.Attention.Items[i]
			break
		}
	}
	if item == nil || item.Count != 1 || item.InstanceID != nil || item.InstanceName != nil {
		t.Errorf("deliveries_failed item = %+v, want global count 1", item)
	}
}
