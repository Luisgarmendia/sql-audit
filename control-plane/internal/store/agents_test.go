package store

import (
	"context"
	"path/filepath"
	"testing"
	"time"
)

func TestUpsertAgent(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "a.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })

	t0 := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	t.Run("bootstraps instance and agent online", func(t *testing.T) {
		if err := s.UpsertAgent(ctx, "ag1", "inst1", "1.0.0", t0); err != nil {
			t.Fatal(err)
		}
		a, err := s.GetAgent(ctx, "ag1")
		if err != nil {
			t.Fatal(err)
		}
		if a.InstanceID != "inst1" || a.Version != "1.0.0" || a.Status != "online" || !a.LastSeenAt.Equal(t0) {
			t.Fatalf("unexpected agent %+v", a)
		}
		var n int
		if err := s.db.QueryRow(`SELECT COUNT(*) FROM instances WHERE id = 'inst1'`).Scan(&n); err != nil || n != 1 {
			t.Fatalf("instance rows = %d, err %v", n, err)
		}
	})
	t.Run("idempotent and refreshes last_seen and version", func(t *testing.T) {
		t1 := t0.Add(time.Minute)
		if err := s.UpsertAgent(ctx, "ag1", "inst1", "1.1.0", t1); err != nil {
			t.Fatal(err)
		}
		a, err := s.GetAgent(ctx, "ag1")
		if err != nil {
			t.Fatal(err)
		}
		if a.Version != "1.1.0" || !a.LastSeenAt.Equal(t1) {
			t.Fatalf("unexpected agent %+v", a)
		}
		var n int
		if err := s.db.QueryRow(`SELECT COUNT(*) FROM agents`).Scan(&n); err != nil || n != 1 {
			t.Fatalf("agent rows = %d, err %v", n, err)
		}
	})
	t.Run("unknown agent", func(t *testing.T) {
		if _, err := s.GetAgent(ctx, "nope"); err == nil {
			t.Fatal("expected error")
		}
	})
}

func TestTouchAgent(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "a.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })

	t0 := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	t.Run("creates missing agent with empty version", func(t *testing.T) {
		if err := s.TouchAgent(ctx, "ag1", "inst1", t0); err != nil {
			t.Fatal(err)
		}
		a, err := s.GetAgent(ctx, "ag1")
		if err != nil {
			t.Fatal(err)
		}
		if a.InstanceID != "inst1" || a.Version != "" || a.Status != "online" || !a.LastSeenAt.Equal(t0) {
			t.Fatalf("unexpected agent %+v", a)
		}
	})
	t.Run("preserves version and refreshes last_seen", func(t *testing.T) {
		if err := s.UpsertAgent(ctx, "ag2", "inst2", "2.0.0", t0); err != nil {
			t.Fatal(err)
		}
		t1 := t0.Add(time.Minute)
		if err := s.TouchAgent(ctx, "ag2", "inst2", t1); err != nil {
			t.Fatal(err)
		}
		a, err := s.GetAgent(ctx, "ag2")
		if err != nil {
			t.Fatal(err)
		}
		if a.Version != "2.0.0" || a.Status != "online" || !a.LastSeenAt.Equal(t1) {
			t.Fatalf("unexpected agent %+v", a)
		}
	})
}
