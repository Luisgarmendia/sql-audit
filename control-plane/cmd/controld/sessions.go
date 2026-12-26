package main

import (
	"context"
	"log/slog"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const sessionPurgeInterval = 10 * time.Minute

// runSessionPurgeLoop deletes expired directory-login sessions and prunes the
// admin audit trail until ctx ends.
func runSessionPurgeLoop(ctx context.Context, st *store.Store, interval time.Duration, log *slog.Logger) {
	purge := func() {
		now := time.Now()
		if n, err := st.PurgeExpiredSessions(ctx, now); err != nil {
			if ctx.Err() == nil {
				log.Error("session purge failed", "error", err)
			}
		} else if n > 0 {
			log.Info("expired sessions purged", "deleted", n)
		}
		if n, err := st.PruneAdminAudit(ctx, now); err != nil {
			if ctx.Err() == nil {
				log.Error("admin audit prune failed", "error", err)
			}
		} else if n > 0 {
			log.Info("admin audit pruned", "deleted", n)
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
