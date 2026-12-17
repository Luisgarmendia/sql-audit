package auth

import (
	"sort"
	"sync"
	"time"
)

const (
	// ThrottleUserMaxFailures is the failure count that locks one username.
	ThrottleUserMaxFailures = 5
	// ThrottleIPMaxFailures is the failure count that locks one client IP. It
	// is higher than the per-username limit so that users behind one NAT or
	// proxy are not locked out by a few mistyped passwords.
	ThrottleIPMaxFailures = 20
	// throttleMaxEntries is the hard cap on tracked keys per Throttle; it
	// bounds memory under a flood of distinct usernames or addresses.
	throttleMaxEntries = 50000
	throttleBaseLock   = 5 * time.Minute
	throttleMaxLock    = 30 * time.Minute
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

// Throttle counts failed logins per key and locks a key after maxFailures
// failures for 5 minutes, doubling each further lockout up to 30. It tracks at
// most maxEntries keys: at the cap it evicts unlocked keys (oldest last failure
// first); when every key is locked, new keys are not tracked.
type Throttle struct {
	mu          sync.Mutex
	entries     map[string]*throttleEntry
	maxFailures int
	maxEntries  int
}

// NewThrottle returns a Throttle for usernames (5 failures to lock).
func NewThrottle() *Throttle { return NewThrottleWithLimit(ThrottleUserMaxFailures) }

// NewThrottleWithLimit returns a Throttle that locks a key after maxFailures.
func NewThrottleWithLimit(maxFailures int) *Throttle {
	return &Throttle{entries: map[string]*throttleEntry{}, maxFailures: maxFailures, maxEntries: throttleMaxEntries}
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
		if len(t.entries) >= t.maxEntries {
			t.evictLocked(now)
			if len(t.entries) >= t.maxEntries {
				// Every tracked key is locked: do not track more. The caller
				// still fails the login, so this never lets anyone in.
				return false, 0
			}
		}
		e = &throttleEntry{}
		t.entries[key] = e
	}
	if !e.lastFail.IsZero() && now.Sub(e.lastFail) > throttleForget && !now.Before(e.lockedUntil) {
		*e = throttleEntry{}
	}
	e.lastFail = now
	e.fails++
	if e.fails < t.maxFailures {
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

// evictLocked frees room at the cap by dropping the unlocked keys with the
// oldest last failure (a tenth of the cap at a time, to amortize the scan).
func (t *Throttle) evictLocked(now time.Time) {
	type kv struct {
		name string
		last time.Time
	}
	var cand []kv
	for k, e := range t.entries {
		if now.Before(e.lockedUntil) {
			continue
		}
		cand = append(cand, kv{k, e.lastFail})
	}
	sort.Slice(cand, func(i, j int) bool { return cand[i].last.Before(cand[j].last) })
	n := t.maxEntries/10 + 1
	if n > len(cand) {
		n = len(cand)
	}
	for _, c := range cand[:n] {
		delete(t.entries, c.name)
	}
}
