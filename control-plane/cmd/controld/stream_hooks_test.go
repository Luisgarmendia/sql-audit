package main

import (
	"context"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

func subscribeCmdHub(t *testing.T, hub *stream.Hub, topics ...string) *stream.Subscriber {
	t.Helper()
	sub, err := hub.Subscribe(stream.SubscribeOptions{Topics: topics})
	if err != nil {
		t.Fatalf("subscribe hub: %v", err)
	}
	t.Cleanup(func() { hub.Unsubscribe(sub.Sub) })
	return sub.Sub
}

func nextCmdHubEvent(t *testing.T, sub *stream.Subscriber) stream.Event {
	t.Helper()
	select {
	case ev := <-sub.Events():
		return ev
	case <-time.After(time.Second):
		t.Fatal("timed out waiting for hub event")
		return stream.Event{}
	}
}

func TestBackupSchedulerPublishesLifecycleEvents(t *testing.T) {
	ctx := context.Background()
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", schedulerBackupPass)
	st, dir := openSchedulerStore(t)
	dataDir := writeSchedulerBackupDataDir(t)
	dest := filepath.Join(dir, "backups")
	if err := os.MkdirAll(dest, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	firstRun := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	if err := st.SaveBackupSchedule(ctx, store.BackupSchedule{
		Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "09:00",
		Destination: dest, RetentionCount: 2,
	}); err != nil {
		t.Fatal(err)
	}
	hub := stream.NewHub()
	t.Cleanup(hub.Close)
	sub := subscribeCmdHub(t, hub, "backups")
	clock := firstRun
	sched := newTestBackupScheduler(st, dataDir, &clock)
	sched.Hub = hub
	if err := runBackupSchedulesOnce(ctx, sched); err != nil {
		t.Fatalf("run once: %v", err)
	}
	started := nextCmdHubEvent(t, sub)
	if started.Type != "backup.started" || started.Data["status"] != "running" ||
		started.Data["last_run_at"] != firstRun.Format(time.RFC3339) {
		t.Fatalf("started event = %q %#v", started.Type, started.Data)
	}
	finished := nextCmdHubEvent(t, sub)
	wantName := "sqlaudit-backup-20260302-090000.sqlbackup"
	if finished.Type != "backup.finished" || finished.Data["status"] != "ok" ||
		finished.Data["file"] != wantName || finished.Data["last_run_at"] != firstRun.Format(time.RFC3339) {
		t.Fatalf("finished event = %q %#v", finished.Type, finished.Data)
	}
}

func TestBackupSchedulerPublishesFailedEventOnPreflightFailure(t *testing.T) {
	ctx := context.Background()
	t.Setenv("CONTROLD_BACKUP_PASSPHRASE", "")
	st, dir := openSchedulerStore(t)
	st.SaveTimeZone(ctx, "UTC")
	firstRun := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	if err := st.SaveBackupSchedule(ctx, store.BackupSchedule{
		Enabled: true, Cadence: store.BackupCadenceDaily, TimeOfDay: "09:00",
		Destination: dir, RetentionCount: 2,
	}); err != nil {
		t.Fatal(err)
	}
	prevRun := firstRun.Add(-24 * time.Hour)
	if err := st.SaveBackupScheduleState(ctx, store.BackupRunState{
		LastRunAt: &prevRun, LastStatus: "ok", LastFile: "previous.sqlbackup",
	}); err != nil {
		t.Fatal(err)
	}
	hub := stream.NewHub()
	t.Cleanup(hub.Close)
	sub := subscribeCmdHub(t, hub, "backups")
	clock := firstRun
	sched := newTestBackupScheduler(st, t.TempDir(), &clock)
	sched.Hub = hub
	if err := runBackupSchedulesOnce(ctx, sched); err != nil {
		t.Fatalf("run once: %v", err)
	}
	ev := nextCmdHubEvent(t, sub)
	if ev.Type != "backup.failed" || ev.Data["status"] != "error" ||
		ev.Data["file"] != "previous.sqlbackup" || !strings.Contains(ev.Data["error"].(string), "passphrase") ||
		ev.Data["last_run_at"] != firstRun.Format(time.RFC3339) {
		t.Fatalf("failed event = %q %#v", ev.Type, ev.Data)
	}
}

func TestIntegritySealHookPublishesCreated(t *testing.T) {
	ctx := context.Background()
	st, _ := openSchedulerStore(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	if err := st.Insert(ctx, store.Event{
		ID: "e1", OccurredAt: base.Add(5 * time.Minute), ReceivedAt: base.Add(10 * time.Minute), InstanceID: "i1",
		Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "sa", Success: false,
		Severity: "info", SessionID: "s", SequenceNo: 1, Raw: `{}`,
	}); err != nil {
		t.Fatal(err)
	}
	hub := stream.NewHub()
	t.Cleanup(hub.Close)
	sub := subscribeCmdHub(t, hub, "integrity")
	now := base.Add(3 * time.Hour)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	if err := runIntegritySealOnce(ctx, st, func() time.Time { return now }, log, hub); err != nil {
		t.Fatal(err)
	}
	ev := nextCmdHubEvent(t, sub)
	if ev.Type != "integrity.seal_created" || ev.Data["count"] != 1 {
		t.Fatalf("integrity event = %q %#v", ev.Type, ev.Data)
	}
}

func TestArchiveHookPublishesUpdated(t *testing.T) {
	env := newArchiveEnv(t, true)
	hub := stream.NewHub()
	t.Cleanup(hub.Close)
	env.ar.Hub = hub
	sub := subscribeCmdHub(t, hub, "archive")
	if err := env.run(t); err != nil {
		t.Fatalf("run: %v", err)
	}
	dates := map[string]bool{}
	for i := 0; i < 2; i++ {
		ev := nextCmdHubEvent(t, sub)
		if ev.Type != "archive.updated" {
			t.Fatalf("archive event = %q %#v", ev.Type, ev.Data)
		}
		dates[ev.Data["date"].(string)] = true
	}
	if !dates["2026-01-01"] || !dates["2026-01-02"] {
		t.Fatalf("archive dates = %v", dates)
	}
}

func TestReportSchedulerPublishesGenerated(t *testing.T) {
	ctx := context.Background()
	st, dir := openSchedulerStore(t)
	dataDir := filepath.Join(dir, "data")
	seedSchedulerInstance(t, st, "i1")
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	if err := st.Insert(ctx, store.Event{
		ID: "ev1", OccurredAt: now.Add(-time.Hour), ReceivedAt: now.Add(-time.Hour), InstanceID: "i1",
		Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", Success: false,
		Severity: "high", SessionID: "s", SequenceNo: 1, Raw: `{}`,
	}); err != nil {
		t.Fatal(err)
	}
	schedRow, err := st.CreateReportSchedule(ctx, store.ReportSchedule{
		Name: "Daily ops", Kind: "instance", InstanceID: "i1", Range: "24h", Cadence: "daily",
		TimeOfDay: "09:00", Format: "csv", Enabled: true, CreatedBy: "admin",
	}, now.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	hub := stream.NewHub()
	t.Cleanup(hub.Close)
	sub := subscribeCmdHub(t, hub, "reports")
	clock := now
	sch := newTestScheduler(st, dataDir, nil, &clock)
	sch.Hub = hub
	if err := runReportSchedulesOnce(ctx, sch); err != nil {
		t.Fatalf("run once: %v", err)
	}
	ev := nextCmdHubEvent(t, sub)
	if ev.Type != "report.generated" || ev.Data["schedule_id"] != schedRow.ID || ev.Data["format"] != "csv" {
		t.Fatalf("report event = %q %#v", ev.Type, ev.Data)
	}
}
