package store_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestReportScheduleStoreCRUDAndValidation(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	seedStoreInstance(t, s, "i1")
	weekday := 1
	created, err := s.CreateReportSchedule(ctx, store.ReportSchedule{
		Name: "Weekly ops", Kind: "instance", InstanceID: "i1", Range: "7d",
		Cadence: "weekly", Weekday: &weekday, TimeOfDay: "09:30", Format: "csv",
		ChannelIDs: []string{"ch1", "ch2"}, Enabled: true, CreatedBy: "admin",
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	if created.ID == "" || created.Name != "Weekly ops" || created.Weekday == nil || *created.Weekday != 1 ||
		len(created.ChannelIDs) != 2 || created.CreatedAt != now || created.UpdatedAt != now || created.CreatedBy != "admin" {
		t.Fatalf("created = %+v", created)
	}
	got, err := s.GetReportSchedule(ctx, created.ID)
	if err != nil || got.Name != created.Name || got.InstanceID != "i1" || got.Enabled != true {
		t.Fatalf("get = %+v, %v", got, err)
	}
	list, err := s.ListReportSchedules(ctx)
	if err != nil || len(list) != 1 || list[0].ID != created.ID {
		t.Fatalf("list = %+v, %v", list, err)
	}
	created.Name = "Edited"
	if _, err := s.UpdateReportSchedule(ctx, created); err != nil {
		t.Fatal(err)
	}
	got, _ = s.GetReportSchedule(ctx, created.ID)
	if got.Name != "Edited" || got.CreatedBy != "admin" {
		t.Fatalf("updated = %+v", got)
	}
	// Invalid update leaves stored values unchanged.
	if _, err := s.UpdateReportSchedule(ctx, store.ReportSchedule{
		ID: created.ID, Name: "Bad", Kind: "nope", Range: "7d", Cadence: "daily", TimeOfDay: "09:00", Format: "csv",
	}); !errors.Is(err, store.ErrInvalidReportSchedule) {
		t.Fatalf("invalid update err = %v", err)
	}
	got, _ = s.GetReportSchedule(ctx, created.ID)
	if got.Name != "Edited" {
		t.Fatalf("stored changed after invalid update: %+v", got)
	}
	invalid := []store.ReportSchedule{
		{Name: "", Kind: "instance", Range: "7d", Cadence: "daily", TimeOfDay: "09:00", Format: "csv"},
		{Name: "x", Kind: "trends", Range: "7d", Cadence: "daily", TimeOfDay: "09:00", Format: "csv"},
		{Name: "x", Kind: "instance", Range: "today", Cadence: "daily", TimeOfDay: "09:00", Format: "csv"},
		{Name: "x", Kind: "instance", Range: "7d", Cadence: "weekly", TimeOfDay: "09:00", Format: "csv"},
		{Name: "x", Kind: "instance", Range: "7d", Cadence: "weekly", Weekday: &weekday, TimeOfDay: "9:00", Format: "csv"},
		{Name: "x", Kind: "instance", Range: "7d", Cadence: "weekly", Weekday: intPtr(7), TimeOfDay: "09:00", Format: "csv"},
		{Name: "x", Kind: "instance", Range: "7d", Cadence: "daily", Weekday: intPtr(1), TimeOfDay: "09:00", Format: "csv"},
		{Name: "x", Kind: "instance", Range: "7d", Cadence: "daily", TimeOfDay: "24:00", Format: "csv"},
		{Name: "x", Kind: "instance", Range: "7d", Cadence: "daily", TimeOfDay: "09:00", Format: "xlsx"},
	}
	for i, in := range invalid {
		if _, err := s.CreateReportSchedule(ctx, in, now); !errors.Is(err, store.ErrInvalidReportSchedule) {
			t.Errorf("invalid[%d] err = %v, want ErrInvalidReportSchedule", i, err)
		}
	}
	runAt := now.Add(24 * time.Hour)
	if err := s.UpdateReportScheduleRun(ctx, created.ID, runAt, "ok", "/tmp/x.csv"); err != nil {
		t.Fatal(err)
	}
	got, _ = s.GetReportSchedule(ctx, created.ID)
	if got.LastRunAt == nil || !got.LastRunAt.Equal(runAt) || got.LastStatus != "ok" || got.LastFile != "/tmp/x.csv" {
		t.Fatalf("after run = %+v", got)
	}
	if err := s.DeleteReportSchedule(ctx, created.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.GetReportSchedule(ctx, created.ID); !errors.Is(err, store.ErrReportScheduleNotFound) {
		t.Fatalf("get deleted err = %v", err)
	}
}

func intPtr(v int) *int { return &v }

func TestMaintenanceWindowStoreCRUD(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	seedStoreInstance(t, s, "i1")
	inst := "i1"
	w, err := s.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		InstanceID: &inst, StartsAt: now, EndsAt: now.Add(2 * time.Hour), Note: "patching", CreatedBy: "admin",
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	if w.ID == "" || w.InstanceID == nil || *w.InstanceID != inst || w.Note != "patching" || w.CreatedBy != "admin" {
		t.Fatalf("created = %+v", w)
	}
	global, err := s.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		StartsAt: now.Add(-time.Hour), EndsAt: now.Add(time.Hour), Note: "all",
	}, now)
	if err != nil || global.InstanceID != nil {
		t.Fatalf("global = %+v, %v", global, err)
	}
	list, err := s.ListMaintenanceWindows(ctx)
	if err != nil || len(list) != 2 {
		t.Fatalf("list = %+v, %v", list, err)
	}
	for _, bad := range []store.MaintenanceWindow{
		{StartsAt: now, EndsAt: now},
		{StartsAt: now.Add(time.Hour), EndsAt: now},
	} {
		if _, err := s.CreateMaintenanceWindow(ctx, bad, now); !errors.Is(err, store.ErrInvalidMaintenanceWindow) {
			t.Errorf("invalid create err = %v", err)
		}
	}
	w.EndsAt = now.Add(3 * time.Hour)
	w.Note = "extended"
	updated, err := s.UpdateMaintenanceWindow(ctx, w)
	if err != nil || !updated.EndsAt.Equal(w.EndsAt) || updated.Note != "extended" {
		t.Fatalf("updated = %+v, %v", updated, err)
	}
	bad := updated
	bad.EndsAt = bad.StartsAt
	if _, err := s.UpdateMaintenanceWindow(ctx, bad); !errors.Is(err, store.ErrInvalidMaintenanceWindow) {
		t.Fatalf("invalid update err = %v", err)
	}
	if err := s.DeleteMaintenanceWindow(ctx, w.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.GetMaintenanceWindow(ctx, w.ID); !errors.Is(err, store.ErrMaintenanceWindowNotFound) {
		t.Fatalf("get deleted err = %v", err)
	}
}

func TestNotificationDeliveryReportSourceAccepted(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	err := s.RecordNotificationDelivery(ctx, store.NotificationDelivery{
		Source: store.DeliverySourceReport, SourceID: "sched1", Status: store.DeliverySent,
		Category: "ok", Message: "delivered", Attempts: 1, CreatedAt: time.Now().UTC(),
	})
	if err != nil {
		t.Fatalf("report source rejected: %v", err)
	}
	got, total, err := s.ListNotificationDeliveries(ctx, store.DeliveryFilter{Source: store.DeliverySourceReport})
	if err != nil || total != 1 || len(got) != 1 || got[0].Source != "report" || got[0].SourceID != "sched1" {
		t.Fatalf("deliveries = %+v total %d err %v", got, total, err)
	}
}
