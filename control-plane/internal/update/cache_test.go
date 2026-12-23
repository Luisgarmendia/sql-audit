package update

import (
	"context"
	"reflect"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestCacheCheckNowCooldown(t *testing.T) {
	now := time.Date(2026, 12, 22, 19, 52, 50, 0, time.UTC)
	var calls atomic.Int32
	c := NewCache(func(context.Context) Status {
		n := calls.Add(1)
		return Status{LatestVersion: "0.1." + string(rune('0'+n)), CheckedAt: now}
	})
	c.now = func() time.Time { return now }

	first := c.CheckNow(context.Background())
	if calls.Load() != 1 || first.LatestVersion != "0.1.1" || !reflect.DeepEqual(c.Status(), first) {
		t.Fatalf("first check: calls=%d status=%+v stored=%+v", calls.Load(), first, c.Status())
	}

	now = now.Add(CheckCooldown - time.Second)
	if got := c.CheckNow(context.Background()); calls.Load() != 1 || !reflect.DeepEqual(got, first) {
		t.Fatalf("within cooldown: calls=%d status=%+v, want cached %+v", calls.Load(), got, first)
	}

	now = now.Add(time.Second)
	if got := c.CheckNow(context.Background()); calls.Load() != 2 || got.LatestVersion != "0.1.2" || !reflect.DeepEqual(c.Status(), got) {
		t.Fatalf("after cooldown: calls=%d status=%+v", calls.Load(), got)
	}
}

func TestCacheRefreshStartsCooldown(t *testing.T) {
	now := time.Date(2026, 12, 22, 19, 52, 50, 0, time.UTC)
	var calls atomic.Int32
	c := NewCache(func(context.Context) Status { calls.Add(1); return Status{LatestVersion: "0.1.29"} })
	c.now = func() time.Time { return now }
	c.Refresh(context.Background())
	c.CheckNow(context.Background())
	if calls.Load() != 1 {
		t.Fatalf("calls = %d, want 1: a periodic refresh counts as a real check", calls.Load())
	}
}

func TestCacheCheckNowConcurrentCallsShareOneCheck(t *testing.T) {
	now := time.Date(2026, 12, 22, 19, 52, 50, 0, time.UTC)
	var calls atomic.Int32
	started := make(chan struct{})
	release := make(chan struct{})
	c := NewCache(func(context.Context) Status {
		calls.Add(1)
		close(started)
		<-release
		return Status{LatestVersion: "0.1.30"}
	})
	c.now = func() time.Time { return now }

	var wg sync.WaitGroup
	results := make([]Status, 4)
	run := func(i int) {
		defer wg.Done()
		results[i] = c.CheckNow(context.Background())
	}
	wg.Add(1)
	go run(0)
	<-started
	for i := 1; i < 4; i++ {
		wg.Add(1)
		go run(i)
	}
	time.Sleep(20 * time.Millisecond)
	close(release)
	wg.Wait()
	if calls.Load() != 1 {
		t.Fatalf("upstream calls = %d, want 1", calls.Load())
	}
	for i, r := range results {
		if r.LatestVersion != "0.1.30" {
			t.Errorf("result %d = %+v, want the shared check", i, r)
		}
	}
}
