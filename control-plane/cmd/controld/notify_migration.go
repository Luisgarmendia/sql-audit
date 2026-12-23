package main

import (
	"context"
	"fmt"
	"log/slog"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// migrateNotificationTargets runs the one-time conversion of the legacy
// notification targets into channels (notification-channels S9). It needs the
// master key to seal the URLs, so it runs at startup rather than as SQL, and
// does nothing once done.
func migrateNotificationTargets(ctx context.Context, st *store.Store, masterKey []byte, now time.Time, log *slog.Logger) error {
	res, err := st.MigrateNotificationTargets(ctx, masterKey, now)
	if err != nil {
		return fmt.Errorf("migrate notification targets: %w", err)
	}
	if res.Ran {
		logMigration(res, log)
	}
	return clearLegacyNotificationTargets(ctx, st, masterKey, log)
}

// clearLegacyNotificationTargets removes the plaintext URL targets the channels
// migration left in alarm_rules and the health settings, once. It never logs a
// URL, only rule ids.
func clearLegacyNotificationTargets(ctx context.Context, st *store.Store, masterKey []byte, log *slog.Logger) error {
	res, err := st.ClearLegacyNotificationTargets(ctx, masterKey)
	if err != nil {
		return fmt.Errorf("clear legacy notification targets: %w", err)
	}
	if !res.Ran {
		return nil
	}
	log.Info("legacy plaintext notification targets cleared", "rules_cleared", res.RulesCleared, "health_cleared", res.HealthCleared)
	for _, id := range res.Kept {
		log.Warn("rule notification target is not represented by a linked channel and was kept", "rule_id", id)
	}
	if res.HealthKept {
		log.Warn("health notification target is not covered by the health channels and was kept")
	}
	return nil
}

func logMigration(res store.NotificationMigration, log *slog.Logger) {
	log.Info("notification targets migrated to channels", "channels_created", res.ChannelsCreated,
		"rules_linked", res.RulesLinked, "health_channel_id", res.HealthChannelID)
	for _, id := range res.Skipped {
		log.Warn("rule notification target is invalid and was not migrated", "rule_id", id)
	}
	if res.HealthSkipped {
		log.Warn("health notification target is invalid and was not migrated")
	}
}
