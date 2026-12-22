package store

import (
	"context"
	"database/sql"
	"errors"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

var routeNow = time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)

func routeRule(t *testing.T, s *Store, name, channel, target string) AlarmRule {
	t.Helper()
	r, err := s.CreateRule(context.Background(), AlarmRule{
		Name: name, Filter: AlarmFilter{Category: "login"}, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 60, NotifyChannel: channel, NotifyTarget: target, Enabled: true,
	}, routeNow)
	if err != nil {
		t.Fatal(err)
	}
	return r
}

func routeChannel(t *testing.T, s *Store, name string) NotificationChannel {
	t.Helper()
	ch, err := s.CreateNotificationChannel(context.Background(), channelKey,
		NotificationChannel{Name: name, Type: ChannelEmail, Recipients: []string{name + "@x.com"}}, routeNow)
	if err != nil {
		t.Fatal(err)
	}
	return ch
}

func tableExists(t *testing.T, db *sql.DB, name string) bool {
	t.Helper()
	var n int
	if err := db.QueryRow(`SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?`, name).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n == 1
}

func TestRoutingMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh database has both tables", func(t *testing.T) {
		s, _ := openChannelStore(t)
		for _, name := range []string{"rule_channels", "notification_deliveries"} {
			if !tableExists(t, s.db, name) {
				t.Fatalf("table %s missing", name)
			}
		}
	})
	t.Run("database at 0019 gains the tables and keeps its rules", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "legacy.db")
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `CREATE TABLE schema_migrations (
			version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
			t.Fatal(err)
		}
		ms, err := loadMigrations()
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range ms {
			if m.version > 19 {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := db.ExecContext(ctx, `INSERT INTO alarm_rules (id, name, filter, group_by, threshold, window_seconds,
			notify_channel, notify_target, enabled, created_at) VALUES ('r1', 'old', '{"category":"login"}', '["principal"]', 1, 60,
			'slack', 'https://hooks.slack.com/x', 1, '2026-01-02T03:04:05.000000000Z')`); err != nil {
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if !tableExists(t, s.db, "rule_channels") || !tableExists(t, s.db, "notification_deliveries") {
			t.Fatal("tables not created on a 0019 database")
		}
		if r, err := s.GetRule(ctx, "r1"); err != nil || r.NotifyChannel != "slack" {
			t.Fatalf("legacy rule = %+v, %v", r, err)
		}
	})
}

func TestRuleChannelsLinkAndCascade(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	r := routeRule(t, s, "r", "log", "")
	b, a := routeChannel(t, s, "b"), routeChannel(t, s, "a")

	if err := s.SetRuleChannels(ctx, r.ID, []string{b.ID, a.ID, a.ID}); err != nil {
		t.Fatal(err)
	}
	ids, err := s.RuleChannelIDs(ctx, r.ID)
	if err != nil || len(ids) != 2 || ids[0] != a.ID || ids[1] != b.ID {
		t.Fatalf("ids = %v, %v (want name order a,b, duplicates collapsed)", ids, err)
	}
	refs, err := s.ListRuleChannelRefs(ctx)
	if err != nil || len(refs[r.ID]) != 2 || refs[r.ID][0] != (ChannelRef{ID: a.ID, Name: "a", Type: ChannelEmail}) {
		t.Fatalf("refs = %+v, %v", refs, err)
	}

	// An unknown channel is rejected and the previous links survive.
	if err := s.SetRuleChannels(ctx, r.ID, []string{a.ID, "missing"}); !errors.Is(err, ErrChannelNotFound) {
		t.Fatalf("unknown channel err = %v", err)
	}
	if err := s.SetRuleChannels(ctx, "nope", []string{a.ID}); !errors.Is(err, ErrAlarmNotFound) {
		t.Fatalf("unknown rule err = %v", err)
	}
	if ids, _ := s.RuleChannelIDs(ctx, r.ID); len(ids) != 2 {
		t.Fatalf("rejected input changed links: %v", ids)
	}

	// Replace and clear.
	if err := s.SetRuleChannels(ctx, r.ID, []string{b.ID}); err != nil {
		t.Fatal(err)
	}
	if ids, _ := s.RuleChannelIDs(ctx, r.ID); len(ids) != 1 || ids[0] != b.ID {
		t.Fatalf("replaced ids = %v", ids)
	}
	if err := s.SetRuleChannels(ctx, r.ID, nil); err != nil {
		t.Fatal(err)
	}
	if ids, _ := s.RuleChannelIDs(ctx, r.ID); len(ids) != 0 {
		t.Fatalf("cleared ids = %v", ids)
	}

	// Deleting the rule removes its links, not the channel.
	if err := s.SetRuleChannels(ctx, r.ID, []string{a.ID}); err != nil {
		t.Fatal(err)
	}
	if err := s.DeleteRule(ctx, r.ID); err != nil {
		t.Fatal(err)
	}
	var n int
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM rule_channels`).Scan(&n); err != nil || n != 0 {
		t.Fatalf("links after rule delete = %d, %v", n, err)
	}
	if _, err := s.GetNotificationChannel(ctx, a.ID); err != nil {
		t.Fatalf("channel lost with its rule: %v", err)
	}
}

func TestDeleteChannelInUse(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	r := routeRule(t, s, "Failed logins", "log", "")
	free, used, healthy := routeChannel(t, s, "free"), routeChannel(t, s, "used"), routeChannel(t, s, "healthy")
	if err := s.SetRuleChannels(ctx, r.ID, []string{used.ID}); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveHealthChannelIDs(ctx, []string{used.ID, healthy.ID}); err != nil {
		t.Fatal(err)
	}

	err := s.DeleteNotificationChannel(ctx, used.ID)
	var inUse *ChannelInUseError
	if !errors.Is(err, ErrChannelInUse) || !errors.As(err, &inUse) {
		t.Fatalf("delete in use err = %v", err)
	}
	want := []ChannelUser{{Kind: "rule", ID: r.ID, Name: "Failed logins"}, {Kind: "health"}}
	if len(inUse.Users) != 2 || inUse.Users[0] != want[0] || inUse.Users[1] != want[1] {
		t.Fatalf("users = %+v, want %+v", inUse.Users, want)
	}
	if _, err := s.GetNotificationChannel(ctx, used.ID); err != nil {
		t.Fatalf("blocked delete removed the channel: %v", err)
	}
	if err := s.DeleteNotificationChannel(ctx, healthy.ID); !errors.Is(err, ErrChannelInUse) {
		t.Fatalf("health-only use err = %v", err)
	}
	if err := s.DeleteNotificationChannel(ctx, free.ID); err != nil {
		t.Fatalf("delete unused: %v", err)
	}
	// Once released, deletion works.
	if err := s.SetRuleChannels(ctx, r.ID, nil); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveHealthChannelIDs(ctx, nil); err != nil {
		t.Fatal(err)
	}
	if err := s.DeleteNotificationChannel(ctx, used.ID); err != nil {
		t.Fatalf("delete released: %v", err)
	}
}

func TestHealthChannelIDs(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	if ids, err := s.LoadHealthChannelIDs(ctx); err != nil || len(ids) != 0 {
		t.Fatalf("default = %v, %v", ids, err)
	}
	a, b := routeChannel(t, s, "a"), routeChannel(t, s, "b")
	if err := s.SaveHealthChannelIDs(ctx, []string{b.ID, a.ID, b.ID}); err != nil {
		t.Fatal(err)
	}
	if ids, _ := s.LoadHealthChannelIDs(ctx); len(ids) != 2 || ids[0] != b.ID || ids[1] != a.ID {
		t.Fatalf("saved = %v", ids)
	}
	if err := s.SaveHealthChannelIDs(ctx, []string{a.ID, "missing"}); !errors.Is(err, ErrChannelNotFound) {
		t.Fatalf("unknown err = %v", err)
	}
	if ids, _ := s.LoadHealthChannelIDs(ctx); len(ids) != 2 {
		t.Fatalf("rejected input changed the setting: %v", ids)
	}
}

func TestEnsureNotificationChannel(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	ch, created, err := s.EnsureNotificationChannel(ctx, channelKey, ChannelSlack, slackURL, routeNow)
	if err != nil || !created || ch.Name != "Slack – hooks.slack.com" || !ch.Enabled {
		t.Fatalf("slack = %+v, %v, %v", ch, created, err)
	}
	if o, _ := s.OpenNotificationChannel(ctx, channelKey, ch.ID); o.URL != slackURL {
		t.Fatalf("sealed url = %q", o.URL)
	}
	same, created, err := s.EnsureNotificationChannel(ctx, channelKey, ChannelSlack, slackURL, routeNow)
	if err != nil || created || same.ID != ch.ID {
		t.Fatalf("same url = %+v, %v, %v", same, created, err)
	}
	// Same host, different token: another channel with a unique name.
	other, created, err := s.EnsureNotificationChannel(ctx, channelKey, ChannelSlack, slackURL+"2", routeNow)
	if err != nil || !created || other.ID == ch.ID || other.Name != "Slack – hooks.slack.com (2)" {
		t.Fatalf("other token = %+v, %v, %v", other, created, err)
	}
	// Same URL under another type is another channel.
	hook, created, err := s.EnsureNotificationChannel(ctx, channelKey, ChannelWebhook, slackURL, routeNow)
	if err != nil || !created || hook.Type != ChannelWebhook || hook.Name != "Webhook – hooks.slack.com" {
		t.Fatalf("webhook = %+v, %v, %v", hook, created, err)
	}
	// Email lists: order and spacing do not matter.
	m1, created, err := s.EnsureNotificationChannel(ctx, channelKey, ChannelEmail, "dba@x.com, ops@x.com", routeNow)
	if err != nil || !created || m1.Name != "Email – dba@x.com (+1)" || len(m1.Recipients) != 2 {
		t.Fatalf("email = %+v, %v, %v", m1, created, err)
	}
	m2, created, err := s.EnsureNotificationChannel(ctx, channelKey, ChannelEmail, "ops@x.com,dba@x.com", routeNow)
	if err != nil || created || m2.ID != m1.ID {
		t.Fatalf("email reordered = %+v, %v, %v", m2, created, err)
	}
	// Invalid targets create nothing.
	before, _ := s.ListNotificationChannels(ctx)
	for _, tc := range []struct{ typ, target string }{
		{ChannelSlack, "https://"}, {ChannelSlack, ""}, {ChannelEmail, " , "}, {"sms", "x"},
	} {
		if _, _, err := s.EnsureNotificationChannel(ctx, channelKey, tc.typ, tc.target, routeNow); !errors.Is(err, ErrInvalidChannel) {
			t.Fatalf("%s %q err = %v", tc.typ, tc.target, err)
		}
	}
	if after, _ := s.ListNotificationChannels(ctx); len(after) != len(before) {
		t.Fatalf("invalid targets created channels: %d -> %d", len(before), len(after))
	}
}

func TestMigrateNotificationTargets(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	r1 := routeRule(t, s, "r1", "slack", slackURL)
	r2 := routeRule(t, s, "r2", "slack", slackURL)
	r3 := routeRule(t, s, "r3", "email", "dba@x.com, ops@x.com")
	r4 := routeRule(t, s, "r4", "log", "")
	r5 := routeRule(t, s, "r5", "webhook", "https://hooks.example.org/h?token=SECRETQ")
	r6 := routeRule(t, s, "r6", "webhook", "https://")
	if err := s.SaveHealthNotify(ctx, HealthNotify{Channel: "email", Target: "ops@x.com,dba@x.com"}); err != nil {
		t.Fatal(err)
	}

	res, err := s.MigrateNotificationTargets(ctx, channelKey, routeNow)
	if err != nil || !res.Ran {
		t.Fatalf("migrate = %+v, %v", res, err)
	}
	chs, _ := s.ListNotificationChannels(ctx)
	if len(chs) != 3 {
		t.Fatalf("channels = %+v, want slack, email, webhook", chs)
	}
	ids1, _ := s.RuleChannelIDs(ctx, r1.ID)
	ids2, _ := s.RuleChannelIDs(ctx, r2.ID)
	if len(ids1) != 1 || len(ids2) != 1 || ids1[0] != ids2[0] {
		t.Fatalf("two rules with the same Slack URL: %v %v, want one shared channel", ids1, ids2)
	}
	if o, _ := s.OpenNotificationChannel(ctx, channelKey, ids1[0]); o.URL != slackURL || o.Type != ChannelSlack {
		t.Fatalf("slack channel = %+v", o)
	}
	ids3, _ := s.RuleChannelIDs(ctx, r3.ID)
	if len(ids3) != 1 {
		t.Fatalf("email rule links = %v", ids3)
	}
	if mail, _ := s.GetNotificationChannel(ctx, ids3[0]); mail.Type != ChannelEmail || len(mail.Recipients) != 2 {
		t.Fatalf("email channel = %+v", mail)
	}
	if ids, _ := s.RuleChannelIDs(ctx, r4.ID); len(ids) != 0 {
		t.Fatalf("log rule got channels: %v", ids)
	}
	if ids, _ := s.RuleChannelIDs(ctx, r5.ID); len(ids) != 1 {
		t.Fatalf("webhook rule links = %v", ids)
	}
	if ids, _ := s.RuleChannelIDs(ctx, r6.ID); len(ids) != 0 || len(res.Skipped) != 1 || res.Skipped[0] != r6.ID {
		t.Fatalf("invalid target: links %v skipped %v", ids, res.Skipped)
	}
	// The health email list reuses the rule's channel (same recipients).
	hids, _ := s.LoadHealthChannelIDs(ctx)
	if len(hids) != 1 || hids[0] != ids3[0] {
		t.Fatalf("health channels = %v, want %s", hids, ids3[0])
	}
	// Legacy columns and settings are untouched.
	if r, _ := s.GetRule(ctx, r1.ID); r.NotifyChannel != "slack" || r.NotifyTarget != slackURL {
		t.Fatalf("legacy columns changed: %+v", r)
	}
	if h, _ := s.LoadHealthNotify(ctx); h.Channel != "email" {
		t.Fatalf("legacy health setting changed: %+v", h)
	}

	// Second run does nothing, even after a new legacy-shaped rule appears.
	routeRule(t, s, "late", "slack", "https://hooks.slack.com/other")
	res2, err := s.MigrateNotificationTargets(ctx, channelKey, routeNow)
	if err != nil || res2.Ran {
		t.Fatalf("second run = %+v, %v", res2, err)
	}
	if after, _ := s.ListNotificationChannels(ctx); len(after) != 3 {
		t.Fatalf("second run created channels: %d", len(after))
	}
}

func TestMigrateNotificationTargetsHealthOnlyAndNone(t *testing.T) {
	ctx := context.Background()
	t.Run("webhook health target becomes a channel", func(t *testing.T) {
		s, _ := openChannelStore(t)
		if err := s.SaveHealthNotify(ctx, HealthNotify{Channel: "webhook", Target: "https://hooks.example.org/h"}); err != nil {
			t.Fatal(err)
		}
		if _, err := s.MigrateNotificationTargets(ctx, channelKey, routeNow); err != nil {
			t.Fatal(err)
		}
		ids, _ := s.LoadHealthChannelIDs(ctx)
		if len(ids) != 1 {
			t.Fatalf("health ids = %v", ids)
		}
		if o, _ := s.OpenNotificationChannel(ctx, channelKey, ids[0]); o.URL != "https://hooks.example.org/h" || o.Type != ChannelWebhook {
			t.Fatalf("channel = %+v", o)
		}
	})
	t.Run("none and empty settings migrate to nothing", func(t *testing.T) {
		s, _ := openChannelStore(t)
		if res, err := s.MigrateNotificationTargets(ctx, channelKey, routeNow); err != nil || !res.Ran {
			t.Fatalf("empty = %+v, %v", res, err)
		}
		if chs, _ := s.ListNotificationChannels(ctx); len(chs) != 0 {
			t.Fatalf("channels = %+v", chs)
		}
		if ids, _ := s.LoadHealthChannelIDs(ctx); len(ids) != 0 {
			t.Fatalf("health ids = %v", ids)
		}
	})
	t.Run("an existing health.channel_ids is kept", func(t *testing.T) {
		s, _ := openChannelStore(t)
		keep := routeChannel(t, s, "keep")
		if err := s.SaveHealthChannelIDs(ctx, []string{keep.ID}); err != nil {
			t.Fatal(err)
		}
		if err := s.SaveHealthNotify(ctx, HealthNotify{Channel: "webhook", Target: "https://hooks.example.org/h"}); err != nil {
			t.Fatal(err)
		}
		if _, err := s.MigrateNotificationTargets(ctx, channelKey, routeNow); err != nil {
			t.Fatal(err)
		}
		if ids, _ := s.LoadHealthChannelIDs(ctx); len(ids) != 1 || ids[0] != keep.ID {
			t.Fatalf("health ids = %v", ids)
		}
	})
}

func TestNotificationDeliveries(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	ch := routeChannel(t, s, "ops")
	long := strings.Repeat("x", 2000)
	rec := func(d NotificationDelivery) {
		t.Helper()
		if err := s.RecordNotificationDelivery(ctx, d); err != nil {
			t.Fatal(err)
		}
	}
	rec(NotificationDelivery{ChannelID: ch.ID, Source: "alarm", SourceID: "inc1", Status: "sent", Category: "ok", Message: "delivered", Attempts: 1, CreatedAt: routeNow})
	rec(NotificationDelivery{ChannelID: ch.ID, Source: "health", SourceID: "ag1", Status: "failed", Category: "http_5xx", Message: long, Attempts: 3, CreatedAt: routeNow.Add(time.Minute)})
	rec(NotificationDelivery{Source: "test", SourceID: "x", Status: "suppressed", Category: "disabled", Message: "off", CreatedAt: routeNow.Add(2 * time.Minute)})

	all, total, err := s.ListNotificationDeliveries(ctx, DeliveryFilter{})
	if err != nil || total != 3 || len(all) != 3 {
		t.Fatalf("all = %d total %d, %v", len(all), total, err)
	}
	if all[0].Source != "test" || all[1].Source != "health" || all[2].Source != "alarm" {
		t.Fatalf("not newest first: %+v", all)
	}
	if all[0].ChannelID != "" || all[1].ChannelName != "ops" || all[1].Attempts != 3 || all[1].SourceID != "ag1" {
		t.Fatalf("fields = %+v", all)
	}
	if n := len([]rune(all[1].Message)); n == 0 || n > 500 {
		t.Fatalf("message length = %d, want bounded", n)
	}
	for name, tc := range map[string]struct {
		f     DeliveryFilter
		want  int
		total int
	}{
		"status":  {DeliveryFilter{Status: "failed"}, 1, 1},
		"channel": {DeliveryFilter{ChannelID: ch.ID}, 2, 2},
		"source":  {DeliveryFilter{Source: "alarm"}, 1, 1},
		"page":    {DeliveryFilter{Limit: 2, Offset: 1}, 2, 3},
		"beyond":  {DeliveryFilter{Limit: 2, Offset: 5}, 0, 3},
	} {
		got, total, err := s.ListNotificationDeliveries(ctx, tc.f)
		if err != nil || len(got) != tc.want || total != tc.total {
			t.Fatalf("%s: %d items total %d, %v", name, len(got), total, err)
		}
	}
	if err := s.RecordNotificationDelivery(ctx, NotificationDelivery{Source: "bogus", Status: "sent", CreatedAt: routeNow}); err == nil {
		t.Fatal("invalid source was stored")
	}

	// Purge removes only rows older than the cutoff.
	n, err := s.DeleteNotificationDeliveriesBefore(ctx, routeNow.Add(time.Minute))
	if err != nil || n != 1 {
		t.Fatalf("purge = %d, %v", n, err)
	}
	if _, total, _ := s.ListNotificationDeliveries(ctx, DeliveryFilter{}); total != 2 {
		t.Fatalf("total after purge = %d", total)
	}
	// History survives the deletion of its channel.
	if err := s.DeleteNotificationChannel(ctx, ch.ID); err != nil {
		t.Fatal(err)
	}
	got, _, _ := s.ListNotificationDeliveries(ctx, DeliveryFilter{Source: "health"})
	if len(got) != 1 || got[0].ChannelID != "" {
		t.Fatalf("history after channel delete = %+v", got)
	}
}

func TestEmptyURLUpdateKeepsSealedBytes(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	ch, err := s.CreateNotificationChannel(ctx, channelKey, NotificationChannel{Name: "S", Type: ChannelSlack, URL: slackURL}, routeNow)
	if err != nil {
		t.Fatal(err)
	}
	sealed := func() []byte {
		var b []byte
		if err := s.db.QueryRow(`SELECT url_enc FROM notification_channels WHERE id = ?`, ch.ID).Scan(&b); err != nil {
			t.Fatal(err)
		}
		return b
	}
	before := sealed()
	if _, err := s.UpdateNotificationChannel(ctx, channelKey, ch.ID, NotificationChannel{Name: "S2", Type: ChannelSlack}, routeNow.Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	if after := sealed(); string(after) != string(before) {
		t.Fatal("an update without url re-sealed or changed the stored bytes")
	}
}

func TestMigrateNotificationTargetsAfterInterruptedRun(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	r1 := routeRule(t, s, "r1", "slack", slackURL)
	r2 := routeRule(t, s, "r2", "slack", slackURL)
	r3 := routeRule(t, s, "r3", "email", "dba@x.com")
	// An earlier run created the Slack channel but stopped before marking itself done.
	pre, created, err := s.EnsureNotificationChannel(ctx, channelKey, ChannelSlack, slackURL, routeNow)
	if err != nil || !created {
		t.Fatalf("pre-created = %+v, %v, %v", pre, created, err)
	}
	res, err := s.MigrateNotificationTargets(ctx, channelKey, routeNow)
	if err != nil || !res.Ran {
		t.Fatalf("migrate = %+v, %v", res, err)
	}
	chs, _ := s.ListNotificationChannels(ctx)
	if len(chs) != 2 {
		t.Fatalf("channels = %+v, want the pre-created Slack and one email, no duplicates", chs)
	}
	for _, r := range []AlarmRule{r1, r2} {
		if ids, _ := s.RuleChannelIDs(ctx, r.ID); len(ids) != 1 || ids[0] != pre.ID {
			t.Fatalf("rule %s links = %v, want [%s]", r.Name, ids, pre.ID)
		}
	}
	if ids, _ := s.RuleChannelIDs(ctx, r3.ID); len(ids) != 1 {
		t.Fatalf("email rule links = %v", ids)
	}
	if again, err := s.MigrateNotificationTargets(ctx, channelKey, routeNow); err != nil || again.Ran {
		t.Fatalf("second call = %+v, %v, want Ran=false", again, err)
	}
}
