package update

import (
	"context"
	"sync"
	"time"
)

// RefreshInterval is how often the cached update status is refreshed after the
// startup check.
const RefreshInterval = time.Hour

// Cache keeps the last update-check status and refreshes it safely from one
// goroutine while HTTP handlers read it from others.
type Cache struct {
	check func(context.Context) Status

	refreshMu sync.Mutex // serialises checks so an older result cannot win
	mu        sync.RWMutex
	status    Status
}

// NewCache returns a cache fed by check; nil means Checker{}.Check.
func NewCache(check func(context.Context) Status) *Cache {
	if check == nil {
		check = Checker{}.Check
	}
	return &Cache{check: check}
}

// Refresh runs one check and stores its result.
func (c *Cache) Refresh(ctx context.Context) Status {
	c.refreshMu.Lock()
	defer c.refreshMu.Unlock()
	st := c.check(ctx)
	c.mu.Lock()
	c.status = st
	c.mu.Unlock()
	return st
}

// Status returns the last stored result. The zero value means no check has
// completed yet.
func (c *Cache) Status() Status {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.status
}

// Run refreshes once immediately and then every interval until ctx is done.
// A non-positive interval means RefreshInterval.
func (c *Cache) Run(ctx context.Context, interval time.Duration) {
	if interval <= 0 {
		interval = RefreshInterval
	}
	c.Refresh(ctx)
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			c.Refresh(ctx)
		}
	}
}
