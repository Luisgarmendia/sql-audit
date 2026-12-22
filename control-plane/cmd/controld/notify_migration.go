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
	if !res.Ran {
		return nil
	}
	log.Info("notification targets migrated to channels", "channels_created", res.ChannelsCreated,
		"rules_linked", res.RulesLinked, "health_channel_id", res.HealthChannelID)
	for _, id := range res.Skipped {
		log.Warn("rule notification target is invalid and was not migrated", "rule_id", id)
	}
	if res.HealthSkipped {
		log.Warn("health notification target is invalid and was not migrated")
	}
	return nil
}
