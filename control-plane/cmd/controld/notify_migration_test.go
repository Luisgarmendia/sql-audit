package main

import (
	"bytes"
	"context"
	"log/slog"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestMigrateNotificationTargetsOnceAtStartup(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	key := bytes.Repeat([]byte{4}, 32)
	now := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	rule, err := st.CreateRule(ctx, store.AlarmRule{
		Name: "r", Filter: store.AlarmFilter{Category: "login"}, GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "slack", NotifyTarget: "https://hooks.slack.com/services/T/B/TOKEN", Enabled: true,
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, nil))
	if err := migrateNotificationTargets(ctx, st, key, now, log); err != nil {
		t.Fatal(err)
	}
	ids, _ := st.RuleChannelIDs(ctx, rule.ID)
	if len(ids) != 1 || !strings.Contains(logs.String(), "notification targets migrated") {
		t.Fatalf("ids = %v logs = %s", ids, logs.String())
	}
	if strings.Contains(logs.String(), "TOKEN") {
		t.Fatalf("log leaks the url: %s", logs.String())
	}
	logs.Reset()
	if err := migrateNotificationTargets(ctx, st, key, now, log); err != nil || logs.Len() != 0 {
		t.Fatalf("second run err = %v logs = %s", err, logs.String())
	}
	if chs, _ := st.ListNotificationChannels(ctx); len(chs) != 1 {
		t.Fatalf("channels = %d, want 1", len(chs))
	}
}

func TestRunRetentionOncePurgesOldNotificationDeliveries(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	now := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	for name, at := range map[string]time.Time{"old": now.AddDate(0, 0, -31), "boundary": now.AddDate(0, 0, -30), "new": now.AddDate(0, 0, -1)} {
		if err := st.RecordNotificationDelivery(ctx, store.NotificationDelivery{
			ID: name, Source: "alarm", SourceID: name, Status: "sent", CreatedAt: at,
		}); err != nil {
			t.Fatal(err)
		}
	}
	// retention_days = 0 disables event purging but not the delivery history purge.
	if err := st.SetRetentionDays(ctx, 0); err != nil {
		t.Fatal(err)
	}
	var logs bytes.Buffer
	if err := runRetentionOnce(ctx, st, func() time.Time { return now }, slog.New(slog.NewTextHandler(&logs, nil))); err != nil {
		t.Fatal(err)
	}
	got, total, err := st.ListNotificationDeliveries(ctx, store.DeliveryFilter{})
	if err != nil || total != 2 {
		t.Fatalf("remaining = %+v (%d), %v; want boundary and new", got, total, err)
	}
	for _, d := range got {
		if d.ID == "old" {
			t.Fatalf("old delivery survived: %+v", got)
		}
	}
	if !strings.Contains(logs.String(), "deleted 1 notification deliveries") {
		t.Fatalf("log = %s", logs.String())
	}
}

func TestMigrateNotificationTargetsInvalidTargetWarnsWithoutURL(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	now := time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
	rule, err := st.CreateRule(ctx, store.AlarmRule{
		Name: "r", Filter: store.AlarmFilter{Category: "login"}, GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "webhook", NotifyTarget: "https:///SECRETTOKEN", Enabled: true,
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	if err := st.SaveHealthNotify(ctx, store.HealthNotify{Channel: "slack", Target: "https:///HEALTHTOKEN"}); err != nil {
		t.Fatal(err)
	}
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, nil))
	if err := migrateNotificationTargets(ctx, st, bytes.Repeat([]byte{4}, 32), now, log); err != nil {
		t.Fatal(err)
	}
	out := logs.String()
	if !strings.Contains(out, "level=WARN") || !strings.Contains(out, rule.ID) || !strings.Contains(out, "health notification target is invalid") {
		t.Fatalf("expected warnings naming the rule and health, got: %s", out)
	}
	for _, leak := range []string{"SECRETTOKEN", "HEALTHTOKEN", "https:"} {
		if strings.Contains(out, leak) {
			t.Fatalf("log leaks %q: %s", leak, out)
		}
	}
}
