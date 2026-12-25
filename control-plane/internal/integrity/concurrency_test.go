package integrity_test

import (
	"context"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/integrity"
	"github.com/sqlaudit/control-plane/internal/store"
)

type slowStore struct {
	*store.Store
	delay time.Duration
}

func (s *slowStore) EventsForPeriod(ctx context.Context, instanceID string, start, end time.Time) ([]store.Event, error) {
	time.Sleep(s.delay)
	return s.Store.EventsForPeriod(ctx, instanceID, start, end)
}

func (s *slowStore) InsertIntegritySeal(ctx context.Context, seal store.IntegritySeal) (bool, error) {
	time.Sleep(s.delay)
	return s.Store.InsertIntegritySeal(ctx, seal)
}

func assertChainLinear(t *testing.T, seals []store.IntegritySeal) {
	t.Helper()
	prev := integrity.ZeroHashHex
	for i, s := range seals {
		if s.PrevHash != prev {
			t.Fatalf("seal %d (hour %s) prev_hash = %s, want %s", i, s.PeriodStart.Format(time.RFC3339), s.PrevHash, prev)
		}
		prev = s.Hash
	}
}

func TestSealConcurrentRangesKeepChainValid(t *testing.T) {
	ctx := context.Background()
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	now := base.Add(5 * time.Hour)
	seed := func(st *store.Store) {
		seedEvent(t, st, "e0", "i1", 1, base.Add(10*time.Minute), "{}")
		if created, err := integrity.SealRange(ctx, st, "i1", base, base.Add(time.Hour), base.Add(time.Hour), 0); err != nil || created != 1 {
			t.Fatalf("initial seal created=%d err=%v", created, err)
		}
		seedEvent(t, st, "e1", "i1", 2, base.Add(time.Hour+10*time.Minute), "{}")
		seedEvent(t, st, "e2", "i1", 3, base.Add(2*time.Hour+10*time.Minute), "{}")
	}

	t.Run("hour 1 and hour 2 start together and both chain", func(t *testing.T) {
		st, _ := openStore(t)
		seed(st)
		slow := &slowStore{Store: st, delay: 50 * time.Millisecond}
		h1, h2 := base.Add(time.Hour), base.Add(2*time.Hour)
		errs := make(chan error, 2)
		var wg sync.WaitGroup
		wg.Add(2)
		go func() {
			defer wg.Done()
			_, err := integrity.SealRange(ctx, slow, "i1", h1, h1.Add(time.Hour), now, 0)
			errs <- err
		}()
		time.Sleep(5 * time.Millisecond)
		go func() {
			defer wg.Done()
			_, err := integrity.SealRange(ctx, slow, "i1", h2, h2.Add(time.Hour), now, 0)
			errs <- err
		}()
		wg.Wait()
		close(errs)
		for err := range errs {
			if err != nil {
				t.Fatal(err)
			}
		}
		seals, err := st.ListIntegritySeals(ctx, "i1", nil, nil)
		if err != nil || len(seals) != 3 {
			t.Fatalf("seals = %d, %v; want 3", len(seals), err)
		}
		assertChainLinear(t, seals)
		ver, err := integrity.Verify(ctx, slow, "i1", nil, nil)
		if err != nil || !ver.Valid || ver.Checked != 3 {
			t.Fatalf("verify = %+v, err=%v; want valid checked 3", ver, err)
		}
	})

	t.Run("hour 2 first then hour 1 skips the earlier gap without breaking", func(t *testing.T) {
		st, _ := openStore(t)
		seed(st)
		slow := &slowStore{Store: st, delay: 50 * time.Millisecond}
		h1, h2 := base.Add(time.Hour), base.Add(2*time.Hour)
		created, err := integrity.SealRange(ctx, slow, "i1", h2, h2.Add(time.Hour), now, 0)
		if err != nil || created != 1 {
			t.Fatalf("hour 2 seal created=%d err=%v", created, err)
		}
		created, err = integrity.SealRange(ctx, slow, "i1", h1, h1.Add(time.Hour), now, 0)
		if err != nil || created != 0 {
			t.Fatalf("earlier gap seal created=%d err=%v, want 0 (append-only skip)", created, err)
		}
		seals, err := st.ListIntegritySeals(ctx, "i1", nil, nil)
		if err != nil || len(seals) != 2 {
			t.Fatalf("seals = %d, %v; want 2 (h0 and h2)", len(seals), err)
		}
		assertChainLinear(t, seals)
		ver, err := integrity.Verify(ctx, slow, "i1", nil, nil)
		if err != nil || !ver.Valid || ver.Checked != 2 {
			t.Fatalf("verify = %+v, err=%v; want valid checked 2", ver, err)
		}
	})
}

func TestSealConcurrentJobAndManualMixedRanges(t *testing.T) {
	ctx := context.Background()
	st, _ := openStore(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	for i := 0; i < 3; i++ {
		seedEvent(t, st, "job"+three(i), "i1", uint64(i+1), base.Add(time.Duration(i)*time.Hour+10*time.Minute), "{}")
	}
	now := base.Add(4 * time.Hour)
	slow := &slowStore{Store: st, delay: 50 * time.Millisecond}
	errs := make(chan error, 2)
	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		_, err := integrity.SealMissing(ctx, slow, now, 24)
		errs <- err
	}()
	time.Sleep(5 * time.Millisecond)
	go func() {
		defer wg.Done()
		_, err := integrity.SealRange(ctx, slow, "i1", base.Add(time.Hour), base.Add(2*time.Hour), now, 0)
		errs <- err
	}()
	wg.Wait()
	close(errs)
	for err := range errs {
		if err != nil {
			t.Fatal(err)
		}
	}
	seals, err := st.ListIntegritySeals(ctx, "i1", nil, nil)
	if err != nil || len(seals) != 3 {
		t.Fatalf("seals = %d, %v; want 3", len(seals), err)
	}
	assertChainLinear(t, seals)
	ver, err := integrity.Verify(ctx, slow, "i1", nil, nil)
	if err != nil || !ver.Valid || ver.Checked != 3 {
		t.Fatalf("verify = %+v, err=%v; want valid checked 3", ver, err)
	}
}
