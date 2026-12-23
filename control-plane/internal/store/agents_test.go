package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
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

func TestAgentUpdateTargetPersistsAcrossReopen(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "a.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t0 := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	if err := s.UpsertAgent(ctx, "ag1", "inst1", "1.0.0", t0); err != nil {
		t.Fatal(err)
	}
	if a, _ := s.GetAgent(ctx, "ag1"); a.UpdateTarget != "" {
		t.Fatalf("new agent target = %q, want empty", a.UpdateTarget)
	}
	if err := s.SetAgentUpdateTarget(ctx, "ag1", "1.2.0"); err != nil {
		t.Fatal(err)
	}
	// A heartbeat refresh must not touch the target.
	if err := s.UpsertAgent(ctx, "ag1", "inst1", "1.0.0", t0.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	s2, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer s2.Close()
	a, err := s2.GetAgent(ctx, "ag1")
	if err != nil || a.UpdateTarget != "1.2.0" || a.Version != "1.0.0" {
		t.Fatalf("after reopen: %+v, %v", a, err)
	}
	list, err := s2.ListAgents(ctx)
	if err != nil || len(list) != 1 || list[0].UpdateTarget != "1.2.0" {
		t.Fatalf("list after reopen: %+v, %v", list, err)
	}
	if err := s2.ClearAgentUpdateTarget(ctx, "ag1"); err != nil {
		t.Fatal(err)
	}
	if a, _ := s2.GetAgent(ctx, "ag1"); a.UpdateTarget != "" {
		t.Fatalf("target after clear = %q", a.UpdateTarget)
	}
}

func TestSetAgentUpdateTargetUnknownAgent(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "a.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	if err := s.SetAgentUpdateTarget(context.Background(), "nope", "1.0.0"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("err = %v, want sql.ErrNoRows", err)
	}
}

func TestMigrationAddsUpdateTargetColumnOnly(t *testing.T) {
	s, err := Open(filepath.Join(t.TempDir(), "a.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	var name, typ string
	var notnull int
	var dflt sql.NullString
	var cid, pk int
	rows, err := s.db.Query(`PRAGMA table_info(agents)`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var cols []string
	for rows.Next() {
		if err := rows.Scan(&cid, &name, &typ, &notnull, &dflt, &pk); err != nil {
			t.Fatal(err)
		}
		cols = append(cols, name)
	}
	want := []string{"id", "instance_id", "version", "cert_serial", "status", "last_seen_at", "created_at", "update_target",
		"supported_actions", "os", "started_at", "restart_blocker"}
	if fmt.Sprint(cols) != fmt.Sprint(want) {
		t.Fatalf("agents columns = %v, want %v", cols, want)
	}
}

func TestResolveAgentUpdateTarget(t *testing.T) {
	ctx := context.Background()
	cases := []struct {
		name, target, reported string
		want                   string
		cleared                bool
	}{
		{"older keeps target", "1.2.0", "1.0.0", "1.2.0", false},
		{"equal clears", "1.2.0", "1.2.0", "", true},
		{"newer clears", "1.2.0", "1.3.0", "", true},
		{"no target", "", "1.0.0", "", false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			s, err := Open(filepath.Join(t.TempDir(), "a.db"))
			if err != nil {
				t.Fatal(err)
			}
			defer s.Close()
			if err := s.UpsertAgent(ctx, "ag1", "i1", tc.reported, time.Now()); err != nil {
				t.Fatal(err)
			}
			if tc.target != "" {
				if err := s.SetAgentUpdateTarget(ctx, "ag1", tc.target); err != nil {
					t.Fatal(err)
				}
			}
			got, err := s.ResolveAgentUpdateTarget(ctx, "ag1", tc.reported)
			if err != nil || got != tc.want {
				t.Fatalf("got %q, %v; want %q", got, err, tc.want)
			}
			a, _ := s.GetAgent(ctx, "ag1")
			if tc.cleared && a.UpdateTarget != "" || !tc.cleared && a.UpdateTarget != tc.target {
				t.Fatalf("stored target = %q (cleared=%v, was %q)", a.UpdateTarget, tc.cleared, tc.target)
			}
		})
	}
}
