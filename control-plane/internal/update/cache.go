package update

import (
	"context"
	"sync"
	"time"
)

// RefreshInterval is how often the cached update status is refreshed after the
// startup check.
const RefreshInterval = time.Hour

// CheckCooldown is the minimum time between two real checks. A forced check
// inside it returns the cached status, which protects the release host from
// repeated button clicks.
const CheckCooldown = 30 * time.Second

// Cache keeps the last update-check status and refreshes it safely from one
// goroutine while HTTP handlers read it from others.
type Cache struct {
	check func(context.Context) Status

	refreshMu sync.Mutex // serialises checks so an older result cannot win
	mu        sync.RWMutex
	status    Status
	checked   time.Time // when the last real check finished; guarded by refreshMu
	now       func() time.Time
}

// NewCache returns a cache fed by check; nil means Checker{}.Check.
func NewCache(check func(context.Context) Status) *Cache {
	if check == nil {
		check = Checker{}.Check
	}
	return &Cache{check: check, now: time.Now}
}

// Refresh runs one check and stores its result.
func (c *Cache) Refresh(ctx context.Context) Status {
	c.refreshMu.Lock()
	defer c.refreshMu.Unlock()
	return c.refreshLocked(ctx)
}

// CheckNow runs a real check on demand. If a real check finished less than
// CheckCooldown ago it returns the cached status instead; callers that arrive
// while a check is running wait for it and share its result.
func (c *Cache) CheckNow(ctx context.Context) Status {
	c.refreshMu.Lock()
	defer c.refreshMu.Unlock()
	if !c.checked.IsZero() && c.now().Sub(c.checked) < CheckCooldown {
		return c.Status()
	}
	return c.refreshLocked(ctx)
}

func (c *Cache) refreshLocked(ctx context.Context) Status {
	st := c.check(ctx)
	c.mu.Lock()
	c.status = st
	c.mu.Unlock()
	c.checked = c.now()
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
