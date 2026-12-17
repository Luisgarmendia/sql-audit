package auth

import (
	"sync"
	"time"
)

const (
	throttleMaxFailures = 5
	throttleBaseLock    = 5 * time.Minute
	throttleMaxLock     = 30 * time.Minute
	// throttleForget is how long a key must stay quiet before its failure
	// history (and lockout escalation) is forgotten.
	throttleForget   = 30 * time.Minute
	throttleSweepAt  = 1024
	throttleMaxLevel = 8
)

type throttleEntry struct {
	fails       int
	level       int
	lockedUntil time.Time
	lastFail    time.Time
}

// Throttle counts failed logins per key (username, client IP) and locks a key
// after 5 failures for 5 minutes, doubling each further lockout up to 30.
type Throttle struct {
	mu      sync.Mutex
	entries map[string]*throttleEntry
}

// NewThrottle returns an empty Throttle.
func NewThrottle() *Throttle {
	return &Throttle{entries: map[string]*throttleEntry{}}
}

// Locked reports whether key is locked at now and for how much longer.
func (t *Throttle) Locked(key string, now time.Time) (time.Duration, bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	e := t.entries[key]
	if e == nil || !now.Before(e.lockedUntil) {
		return 0, false
	}
	return e.lockedUntil.Sub(now), true
}

// Fail records a failed attempt and reports whether it triggered a lockout and
// the lock duration.
func (t *Throttle) Fail(key string, now time.Time) (locked bool, d time.Duration) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if len(t.entries) >= throttleSweepAt {
		t.sweepLocked(now)
	}
	e := t.entries[key]
	if e == nil {
		e = &throttleEntry{}
		t.entries[key] = e
	}
	if !e.lastFail.IsZero() && now.Sub(e.lastFail) > throttleForget && !now.Before(e.lockedUntil) {
		*e = throttleEntry{}
	}
	e.lastFail = now
	e.fails++
	if e.fails < throttleMaxFailures {
		return false, 0
	}
	e.fails = 0
	if e.level < throttleMaxLevel {
		e.level++
	}
	d = throttleBaseLock << (e.level - 1)
	if d > throttleMaxLock {
		d = throttleMaxLock
	}
	e.lockedUntil = now.Add(d)
	return true, d
}

// Reset forgets key, e.g. after a successful login.
func (t *Throttle) Reset(key string) {
	t.mu.Lock()
	delete(t.entries, key)
	t.mu.Unlock()
}

func (t *Throttle) sweepLocked(now time.Time) {
	for k, e := range t.entries {
		if now.Sub(e.lastFail) > throttleForget && !now.Before(e.lockedUntil) {
			delete(t.entries, k)
		}
	}
}
