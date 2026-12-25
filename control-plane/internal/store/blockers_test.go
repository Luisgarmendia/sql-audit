package store_test

import (
	"bytes"
	"context"
	"errors"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func seedStoreInstance(t *testing.T, s *store.Store, id string) {
	t.Helper()
	if err := s.CreateInstance(context.Background(), store.InstanceRecord{
		ID: id, Name: id, Engine: "sql_server", Host: "localhost", Port: 1433,
		Environment: "dev", Categories: "login,ddl",
	}); err != nil {
		t.Fatalf("create instance %s: %v", id, err)
	}
}

func TestSchedulesAndWindowsRejectUnknownInstances(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	if _, err := s.CreateReportSchedule(ctx, store.ReportSchedule{
		Name: "S", Kind: "instance", InstanceID: "missing", Range: "24h",
		Cadence: "daily", TimeOfDay: "09:00", Format: "csv", Enabled: true,
	}, now); !errors.Is(err, store.ErrInvalidReportSchedule) {
		t.Fatalf("schedule unknown instance err = %v", err)
	}
	inst := "missing"
	if _, err := s.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{
		InstanceID: &inst, StartsAt: now, EndsAt: now.Add(time.Hour),
	}, now); !errors.Is(err, store.ErrInvalidMaintenanceWindow) {
		t.Fatalf("window unknown instance err = %v", err)
	}
	t.Run("update rejects unknown instance", func(t *testing.T) {
		seedStoreInstance(t, s, "i1")
		sched, err := s.CreateReportSchedule(ctx, store.ReportSchedule{
			Name: "S", Kind: "instance", InstanceID: "i1", Range: "24h",
			Cadence: "daily", TimeOfDay: "09:00", Format: "csv", Enabled: true,
		}, now)
		if err != nil {
			t.Fatal(err)
		}
		sched.InstanceID = "missing"
		if _, err := s.UpdateReportSchedule(ctx, sched); !errors.Is(err, store.ErrInvalidReportSchedule) {
			t.Fatalf("schedule update unknown instance err = %v", err)
		}
		i1 := "i1"
		win, err := s.CreateMaintenanceWindow(ctx, store.MaintenanceWindow{InstanceID: &i1, StartsAt: now, EndsAt: now.Add(time.Hour)}, now)
		if err != nil {
			t.Fatal(err)
		}
		missing := "missing"
		win.InstanceID = &missing
		if _, err := s.UpdateMaintenanceWindow(ctx, win); !errors.Is(err, store.ErrInvalidMaintenanceWindow) {
			t.Fatalf("window update unknown instance err = %v", err)
		}
	})
}

func TestReportScheduleBlocksChannelDeletion(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	key := bytes.Repeat([]byte{2}, 32)
	ch, err := s.CreateNotificationChannel(ctx, key, store.NotificationChannel{
		Name: "Ops", Type: store.ChannelEmail, Recipients: []string{"ops@example.com"},
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	sched, err := s.CreateReportSchedule(ctx, store.ReportSchedule{
		Name: "Reports", Kind: "instance", Range: "24h", Cadence: "daily",
		TimeOfDay: "09:00", Format: "csv", ChannelIDs: []string{ch.ID}, Enabled: true,
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	err = s.DeleteNotificationChannel(ctx, ch.ID)
	var inUse *store.ChannelInUseError
	if !errors.Is(err, store.ErrChannelInUse) || !errors.As(err, &inUse) {
		t.Fatalf("delete in-use channel err = %v", err)
	}
	if len(inUse.Users) != 1 || inUse.Users[0].Kind != "report_schedule" || inUse.Users[0].ID != sched.ID || inUse.Users[0].Name != "Reports" {
		t.Fatalf("channel users = %+v", inUse.Users)
	}
	if err := s.DeleteReportSchedule(ctx, sched.ID); err != nil {
		t.Fatal(err)
	}
	if err := s.DeleteNotificationChannel(ctx, ch.ID); err != nil {
		t.Fatalf("delete after schedule removal: %v", err)
	}
}
