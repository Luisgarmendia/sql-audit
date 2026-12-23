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

func cleanupFixture(t *testing.T) (*store.Store, []byte, time.Time) {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { st.Close() })
	return st, bytes.Repeat([]byte{4}, 32), time.Date(2026, 3, 10, 12, 0, 0, 0, time.UTC)
}

func newLegacyRule(t *testing.T, st *store.Store, name, channel, target string, now time.Time) store.AlarmRule {
	t.Helper()
	r, err := st.CreateRule(context.Background(), store.AlarmRule{
		Name: name, Filter: store.AlarmFilter{Category: "login"}, GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: channel, NotifyTarget: target, Enabled: true,
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	return r
}

func ruleTarget(t *testing.T, st *store.Store, id string) string {
	t.Helper()
	r, err := st.GetRule(context.Background(), id)
	if err != nil {
		t.Fatal(err)
	}
	return r.NotifyTarget
}

func TestMigrateNotificationTargetsClearsCoveredLegacyTargets(t *testing.T) {
	ctx := context.Background()
	st, key, now := cleanupFixture(t)
	slack := newLegacyRule(t, st, "slack", "slack", "https://hooks.slack.com/services/T/B/SLACKTOKEN", now)
	email := newLegacyRule(t, st, "email", "email", "dba@example.com", now)
	if err := st.SaveHealthNotify(ctx, store.HealthNotify{Channel: "slack", Target: "https://hooks.slack.com/services/T/B/SLACKTOKEN"}); err != nil {
		t.Fatal(err)
	}
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, nil))
	if err := migrateNotificationTargets(ctx, st, key, now, log); err != nil {
		t.Fatal(err)
	}
	if got := ruleTarget(t, st, slack.ID); got != "" {
		t.Fatalf("slack target = %q, want cleared", got)
	}
	if got := ruleTarget(t, st, email.ID); got != "dba@example.com" {
		t.Fatalf("email target = %q, want kept", got)
	}
	if h, _ := st.LoadHealthNotify(ctx); h.Target != "" {
		t.Fatalf("health target = %q, want deleted", h.Target)
	}
	if strings.Contains(logs.String(), "SLACKTOKEN") || strings.Contains(logs.String(), "hooks.slack.com") {
		t.Fatalf("log leaks the url: %s", logs.String())
	}
	ids, _ := st.RuleChannelIDs(ctx, slack.ID)
	if len(ids) != 1 {
		t.Fatalf("slack rule lost its channel: %v", ids)
	}
	// second run: nothing logged, nothing changes
	logs.Reset()
	if err := migrateNotificationTargets(ctx, st, key, now, log); err != nil || logs.Len() != 0 {
		t.Fatalf("second run err = %v logs = %s", err, logs.String())
	}
}

func TestMigrateNotificationTargetsKeepsUncoveredTargetsWithoutLoggingURL(t *testing.T) {
	ctx := context.Background()
	st, key, now := cleanupFixture(t)
	rule := newLegacyRule(t, st, "r", "slack", "https://hooks.slack.com/services/T/B/ORIGINAL", now)
	// Mark the channel migration done (without the cleanup), then add a rule whose URL has no linked channel.
	if _, err := st.MigrateNotificationTargets(ctx, key, now); err != nil {
		t.Fatal(err)
	}
	orphan := newLegacyRule(t, st, "orphan", "webhook", "https://example.com/hook/ORPHANTOKEN", now)
	if err := st.SaveHealthNotify(ctx, store.HealthNotify{Channel: "webhook", Target: "https://example.com/hook/HEALTHORPHAN"}); err != nil {
		t.Fatal(err)
	}
	if err := st.SaveHealthChannelIDs(ctx, nil); err != nil {
		t.Fatal(err)
	}
	_ = rule
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, nil))
	if err := clearLegacyNotificationTargets(ctx, st, key, log); err != nil {
		t.Fatal(err)
	}
	if got := ruleTarget(t, st, orphan.ID); got == "" {
		t.Fatal("uncovered target was cleared")
	}
	if h, _ := st.LoadHealthNotify(ctx); h.Target == "" {
		t.Fatal("uncovered health target was deleted")
	}
	out := logs.String()
	if !strings.Contains(out, "level=WARN") || !strings.Contains(out, orphan.ID) {
		t.Fatalf("expected warning naming the rule: %s", out)
	}
	for _, leak := range []string{"ORPHANTOKEN", "HEALTHORPHAN", "example.com", "https:"} {
		if strings.Contains(out, leak) {
			t.Fatalf("log leaks %q: %s", leak, out)
		}
	}
}

func TestClearLegacyNotificationTargetsWaitsForChannelMigration(t *testing.T) {
	ctx := context.Background()
	st, key, now := cleanupFixture(t)
	rule := newLegacyRule(t, st, "r", "slack", "https://hooks.slack.com/services/T/B/TOKEN", now)
	if err := clearLegacyNotificationTargets(ctx, st, key, slog.New(slog.NewTextHandler(&bytes.Buffer{}, nil))); err != nil {
		t.Fatal(err)
	}
	if got := ruleTarget(t, st, rule.ID); got == "" {
		t.Fatal("target cleared before channels were migrated")
	}
}
