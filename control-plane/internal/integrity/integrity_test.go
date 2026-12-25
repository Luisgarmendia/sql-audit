package integrity_test

import (
	"context"
	"database/sql"
	"path/filepath"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/integrity"
	"github.com/sqlaudit/control-plane/internal/store"
)

func seedEvent(t *testing.T, st *store.Store, id, inst string, seq uint64, received time.Time, raw string) {
	t.Helper()
	err := st.Insert(context.Background(), store.Event{
		ID: id, OccurredAt: received.Add(-time.Second), ReceivedAt: received,
		InstanceID: inst, DatabaseName: strPtr("db"), Engine: "sql_server",
		Category: "login", Action: "LOGIN_FAILED", Principal: "sa",
		Success: false, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: raw,
	})
	if err != nil {
		t.Fatal(err)
	}
}

func strPtr(s string) *string { return &s }

func openStore(t *testing.T) (*store.Store, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "seals.db")
	st, err := store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return st, path
}

func TestSealChainAcrossHoursWithMissingHourSkipped(t *testing.T) {
	ctx := context.Background()
	st, _ := openStore(t)
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	// Events out of insert order: hour 10 (two events), hour 11 empty, hour 12 (one event).
	seedEvent(t, st, "e2", "i1", 2, base.Add(20*time.Minute), `{"n":2}`)
	seedEvent(t, st, "e1", "i1", 1, base.Add(10*time.Minute), `{"n":1}`)
	seedEvent(t, st, "e3", "i1", 3, base.Add(2*time.Hour+5*time.Minute), `{"n":3}`)
	now := base.Add(3 * time.Hour)

	created, err := integrity.SealMissing(ctx, st, now, 24)
	if err != nil {
		t.Fatal(err)
	}
	if created != 2 {
		t.Fatalf("created = %d, want 2 (empty hour 11 skipped)", created)
	}
	seals, err := st.ListIntegritySeals(ctx, "i1", nil, nil)
	if err != nil {
		t.Fatal(err)
	}
	if len(seals) != 2 {
		t.Fatalf("seals = %+v, want 2", seals)
	}
	h10, h12 := seals[0], seals[1]
	if !h10.PeriodStart.Equal(base) || !h10.PeriodEnd.Equal(base.Add(time.Hour)) || h10.EventCount != 2 {
		t.Fatalf("hour 10 seal = %+v", h10)
	}
	if !h12.PeriodStart.Equal(base.Add(2*time.Hour)) || h12.EventCount != 1 {
		t.Fatalf("hour 12 seal = %+v", h12)
	}
	if h10.PrevHash != integrity.ZeroHashHex {
		t.Fatalf("first prev_hash = %q, want zero hash", h10.PrevHash)
	}
	if h12.PrevHash != h10.Hash {
		t.Fatalf("hour 12 prev_hash = %q, want hour 10 hash %q (empty hour 11 skipped)", h12.PrevHash, h10.Hash)
	}
	if len(h10.Hash) != 64 || len(h12.Hash) != 64 || h10.Hash == h12.Hash {
		t.Fatalf("hashes = %q / %q", h10.Hash, h12.Hash)
	}

	// Idempotent: sealing again creates nothing and changes no seal.
	created, err = integrity.SealRange(ctx, st, "i1", base, base.Add(3*time.Hour), now, 0)
	if err != nil || created != 0 {
		t.Fatalf("repeat seal created=%d err=%v, want 0", created, err)
	}
	again, _ := st.ListIntegritySeals(ctx, "i1", nil, nil)
	if len(again) != 2 || again[0].Hash != h10.Hash || again[1].Hash != h12.Hash {
		t.Fatalf("repeat seal changed seals: %+v", again)
	}

	res, err := integrity.Verify(ctx, st, "i1", nil, nil)
	if err != nil {
		t.Fatal(err)
	}
	if !res.Valid || res.Checked != 2 || len(res.Mismatches) != 0 {
		t.Fatalf("verify = %+v, want valid checked 2", res)
	}
}

func TestVerifyDetectsChangedRemovedAndAddedEvents(t *testing.T) {
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	now := base.Add(2 * time.Hour)
	ctx := context.Background()

	t.Run("changed event raw changes hash", func(t *testing.T) {
		st, path := openStore(t)
		seedEvent(t, st, "e1", "i1", 1, base.Add(10*time.Minute), `{"n":1}`)
		seedEvent(t, st, "e2", "i1", 2, base.Add(20*time.Minute), `{"n":2}`)
		if created, err := integrity.SealMissing(ctx, st, now, 24); err != nil || created != 1 {
			t.Fatalf("seal created=%d err=%v", created, err)
		}
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `UPDATE audit_events SET raw = '{"tampered":true}' WHERE id = 'e1'`); err != nil {
			t.Fatal(err)
		}
		_ = db.Close()
		res, err := integrity.Verify(ctx, st, "i1", nil, nil)
		if err != nil {
			t.Fatal(err)
		}
		if res.Valid || res.Checked != 1 || len(res.Mismatches) != 1 {
			t.Fatalf("verify = %+v, want invalid with one mismatch", res)
		}
		m := res.Mismatches[0]
		if !m.PeriodStart.Equal(base) || !m.PeriodEnd.Equal(base.Add(time.Hour)) || m.Reason != "hash_mismatch" {
			t.Fatalf("mismatch = %+v, want hash_mismatch for hour 10", m)
		}
	})

	t.Run("removed event changes count", func(t *testing.T) {
		st, path := openStore(t)
		seedEvent(t, st, "e1", "i1", 1, base.Add(10*time.Minute), `{"n":1}`)
		seedEvent(t, st, "e2", "i1", 2, base.Add(20*time.Minute), `{"n":2}`)
		if created, err := integrity.SealMissing(ctx, st, now, 24); err != nil || created != 1 {
			t.Fatalf("seal created=%d err=%v", created, err)
		}
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `DELETE FROM audit_events WHERE id = 'e2'`); err != nil {
			t.Fatal(err)
		}
		_ = db.Close()
		res, err := integrity.Verify(ctx, st, "i1", nil, nil)
		if err != nil {
			t.Fatal(err)
		}
		if res.Valid || len(res.Mismatches) != 1 || res.Mismatches[0].Reason != "event_count_mismatch" {
			t.Fatalf("verify = %+v, want event_count_mismatch", res)
		}
	})

	t.Run("added event changes count", func(t *testing.T) {
		st, _ := openStore(t)
		seedEvent(t, st, "e1", "i1", 1, base.Add(10*time.Minute), `{"n":1}`)
		if created, err := integrity.SealMissing(ctx, st, now, 24); err != nil || created != 1 {
			t.Fatalf("seal created=%d err=%v", created, err)
		}
		seedEvent(t, st, "e2", "i1", 2, base.Add(40*time.Minute), `{"n":2}`)
		res, err := integrity.Verify(ctx, st, "i1", nil, nil)
		if err != nil {
			t.Fatal(err)
		}
		if res.Valid || len(res.Mismatches) != 1 || res.Mismatches[0].Reason != "event_count_mismatch" {
			t.Fatalf("verify = %+v, want event_count_mismatch", res)
		}
	})
}

func TestSealBoundAndNeverSealsOpenHour(t *testing.T) {
	ctx := context.Background()
	st, _ := openStore(t)
	base := time.Date(2026, 5, 1, 0, 0, 0, 0, time.UTC)
	for i := 0; i < 25; i++ {
		seedEvent(t, st, "h"+three(i), "i1", uint64(i+1), base.Add(time.Duration(i)*time.Hour+10*time.Minute), `{"n":1}`)
	}
	now := base.Add(25*time.Hour + 30*time.Minute) // hour 25 is open; hours 0..24 closed, 25 events
	created, err := integrity.SealMissing(ctx, st, now, 24)
	if err != nil || created != 24 {
		t.Fatalf("first run created=%d err=%v, want 24", created, err)
	}
	created, err = integrity.SealMissing(ctx, st, now, 24)
	if err != nil || created != 1 {
		t.Fatalf("second run created=%d err=%v, want 1", created, err)
	}
	res, err := integrity.Verify(ctx, st, "i1", nil, nil)
	if err != nil || !res.Valid || res.Checked != 25 {
		t.Fatalf("verify = %+v, err=%v", res, err)
	}

	// A range ending in the current open hour is refused, never sealed.
	openStart := base.Add(25 * time.Hour)
	seedEvent(t, st, "open", "i1", 999, openStart.Add(5*time.Minute), `{"n":9}`)
	if _, err := integrity.SealRange(ctx, st, "i1", openStart, openStart.Add(time.Hour), now, 0); err == nil {
		t.Fatal("SealRange must refuse a range that includes the current open hour")
	}
	seals, _ := st.ListIntegritySeals(ctx, "i1", nil, nil)
	if len(seals) != 25 {
		t.Fatalf("open hour was sealed: %d seals", len(seals))
	}
}

func three(i int) string {
	return string([]byte{'0' + byte(i/10), '0' + byte(i%10)})
}
