package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"time"

	"github.com/sqlaudit/control-plane/internal/integrity"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

const (
	// integritySealInterval is how often the background sealer runs.
	integritySealInterval = 15 * time.Minute
	// integritySealBatch bounds how many hours are sealed per instance per run.
	integritySealBatch = 24
)

// runIntegritySealOnce seals missing completed UTC hours for every instance
// with stored events, bounded per instance per run.
func runIntegritySealOnce(ctx context.Context, st *store.Store, now func() time.Time, log *slog.Logger, hubs ...*stream.Hub) error {
	var hub *stream.Hub
	for _, h := range hubs {
		if h != nil {
			hub = h
			break
		}
	}
	created, err := integrity.SealMissing(ctx, st, now().UTC(), integritySealBatch)
	if err != nil {
		if hub != nil {
			hub.Publish("integrity.seal_failed", map[string]any{"error": err.Error()})
		}
		return fmt.Errorf("integrity seals: %w", err)
	}
	if created > 0 {
		if hub != nil {
			hub.Publish("integrity.seal_created", map[string]any{"count": created})
		}
		log.Info("integrity seals created", "created", created)
	}
	return nil
}

func runIntegritySealLoop(ctx context.Context, st *store.Store, interval time.Duration, log *slog.Logger, hubs ...*stream.Hub) {
	if interval <= 0 {
		interval = integritySealInterval
	}
	run := func() {
		if err := runIntegritySealOnce(ctx, st, time.Now, log, hubs...); err != nil && !errors.Is(err, context.Canceled) {
			log.Error("integrity seal job failed", "error", err)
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
