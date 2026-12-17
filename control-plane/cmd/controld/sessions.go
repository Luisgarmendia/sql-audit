package main

import (
	"context"
	"log/slog"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const sessionPurgeInterval = 10 * time.Minute

// runSessionPurgeLoop deletes expired directory-login sessions until ctx ends.
func runSessionPurgeLoop(ctx context.Context, st *store.Store, interval time.Duration, log *slog.Logger) {
	purge := func() {
		n, err := st.PurgeExpiredSessions(ctx, time.Now())
		if err != nil {
			if ctx.Err() == nil {
				log.Error("session purge failed", "error", err)
			}
			return
		}
		if n > 0 {
			log.Info("expired sessions purged", "deleted", n)
		}
	}
	purge()
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			purge()
		}
	}
}
