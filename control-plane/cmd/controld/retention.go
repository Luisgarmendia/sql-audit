package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const retentionBatchSize = 5000

func runRetentionOnce(ctx context.Context, st *store.Store, now func() time.Time, log *slog.Logger) error {
	// Delivery history has its own fixed retention, independent of retention_days.
	purged, err := st.DeleteNotificationDeliveriesBefore(ctx, now().UTC().AddDate(0, 0, -store.DeliveryRetentionDays))
	if err != nil {
		return fmt.Errorf("retention: %w", err)
	}
	if purged > 0 {
		log.Info(fmt.Sprintf("retention: deleted %d notification deliveries older than %d days", purged, store.DeliveryRetentionDays), "deleted", purged)
	}
	days, err := st.RetentionDays(ctx)
	if err != nil {
		return fmt.Errorf("retention: read retention_days: %w", err)
	}
	if days <= 0 {
		return nil
	}
	cutoff := now().UTC().AddDate(0, 0, -days)
	deleted, err := st.DeleteEventsBefore(ctx, cutoff, retentionBatchSize)
	if err != nil {
		return fmt.Errorf("retention: delete events: %w", err)
	}
	if err := st.Checkpoint(ctx); err != nil {
		return fmt.Errorf("retention: checkpoint: %w", err)
	}
	if deleted > 0 {
		date := cutoff.Format(time.RFC3339)
		log.Info(fmt.Sprintf("retention: deleted %d events older than %s", deleted, date), "deleted", deleted, "older_than", date)
	}
	return nil
}

func runRetentionLoop(ctx context.Context, st *store.Store, interval time.Duration, log *slog.Logger) {
	if interval <= 0 {
		interval = time.Hour
	}
	run := func() {
		if err := runRetentionOnce(ctx, st, time.Now, log); err != nil && !errors.Is(err, context.Canceled) {
			log.Error("retention job failed", "error", err)
		}
	}
	run()
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			run()
		}
	}
}
