package main

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

func seedSchedulerInstance(t *testing.T, st *store.Store, id string) {
	t.Helper()
	if err := st.CreateInstance(context.Background(), store.InstanceRecord{
		ID: id, Name: id, Engine: "sql_server", Host: "localhost", Port: 1433,
		Environment: "dev", Categories: "login,ddl",
	}); err != nil {
		t.Fatalf("create instance %s: %v", id, err)
	}
}

func TestReportScheduleDueSpringForwardAndFallBack(t *testing.T) {
	ny, err := time.LoadLocation("America/New_York")
	if err != nil {
		t.Fatal(err)
	}
	daily := store.ReportSchedule{Enabled: true, Cadence: "daily", TimeOfDay: "02:30"}
	beforeGap := time.Date(2026, 3, 8, 1, 59, 0, 0, ny)
	if reportScheduleDue(daily, beforeGap, ny) {
		t.Fatal("02:30 schedule was due at 01:59 on spring-forward day")
	}
	afterGap := time.Date(2026, 3, 8, 3, 0, 0, 0, ny)
	if !reportScheduleDue(daily, afterGap, ny) {
		t.Fatal("02:30 schedule was not due at 03:00 on spring-forward day")
	}
	missed := time.Date(2026, 3, 8, 5, 0, 0, 0, ny)
	if !reportScheduleDue(daily, missed, ny) {
		t.Fatal("missed 02:30 schedule was not due later the same local day")
	}

	fall := store.ReportSchedule{Enabled: true, Cadence: "daily", TimeOfDay: "01:30"}
	first := time.Date(2026, 11, 1, 5, 30, 0, 0, time.UTC) // 01:30 EDT
	if !reportScheduleDue(fall, first, ny) {
		t.Fatal("fall-back first 01:30 should be due")
	}
	fall.LastRunAt = &first
	second := time.Date(2026, 11, 1, 6, 30, 0, 0, time.UTC) // repeated 01:30 EST
	if reportScheduleDue(fall, second, ny) {
		t.Fatal("fall-back repeated 01:30 ran twice in the same local period")
	}
}

func TestReportSchedulerConcurrentTicksClaimOnce(t *testing.T) {
	ctx := context.Background()
	st, dir := openSchedulerStore(t)
	dataDir := filepath.Join(dir, "data")
	seedSchedulerInstance(t, st, "i1")
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	ch, err := st.CreateNotificationChannel(ctx, schedulerTestKey, store.NotificationChannel{
		Name: "Hook", Type: store.ChannelWebhook, URL: srv.URL,
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	sched, err := st.CreateReportSchedule(ctx, store.ReportSchedule{
		Name: "Concurrent", Kind: "instance", InstanceID: "i1", Range: "24h", Cadence: "daily",
		TimeOfDay: "09:00", Format: "csv", ChannelIDs: []string{ch.ID}, Enabled: true, CreatedBy: "admin",
	}, now.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	var builds atomic.Int32
	started := make(chan struct{})
	release := make(chan struct{})
	clock := now
	sch := newTestScheduler(st, dataDir, &rules.Router{
		Store: st, Deliverer: rules.NewDeliverer(nil), MasterKey: schedulerTestKey,
		Logger: slog.New(slog.NewTextHandler(io.Discard, nil)), Now: func() time.Time { return now },
	}, &clock)
	sch.Build = func(_ context.Context, _ *store.Store, _ *slog.Logger, _ func() time.Time, _, _ string, _ url.Values) ([]byte, string, error) {
		if builds.Add(1) == 1 {
			close(started)
		}
		<-release
		return []byte("# Informe\n"), "text/csv; charset=utf-8", nil
	}
	firstDone := make(chan error, 1)
	go func() { firstDone <- runReportSchedulesOnce(ctx, sch) }()
	select {
	case <-started:
	case <-time.After(2 * time.Second):
		t.Fatal("first tick did not reach build")
	}
	secondDone := make(chan error, 1)
	go func() { secondDone <- runReportSchedulesOnce(ctx, sch) }()
	select {
	case err := <-secondDone:
		if err != nil {
			t.Fatalf("second tick: %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("second tick blocked behind first")
	}
	close(release)
	if err := <-firstDone; err != nil {
		t.Fatalf("first tick: %v", err)
	}
	if builds.Load() != 1 {
		t.Fatalf("builds = %d, want 1", builds.Load())
	}
	if hits.Load() != 1 {
		t.Fatalf("notifications = %d, want 1", hits.Load())
	}
	got, err := st.GetReportSchedule(ctx, sched.ID)
	if err != nil || got.LastStatus != "ok" || got.LastRunAt == nil {
		t.Fatalf("schedule after concurrent ticks = %+v, %v", got, err)
	}
	deliveries, total, err := st.ListNotificationDeliveries(ctx, store.DeliveryFilter{Source: store.DeliverySourceReport})
	if err != nil || total != 1 || deliveries[0].SourceID != sched.ID {
		t.Fatalf("deliveries = %+v total %d err %v", deliveries, total, err)
	}
}
