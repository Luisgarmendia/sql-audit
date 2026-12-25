package main

import (
	"context"
	"io"
	"log/slog"
	"path/filepath"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestRunIntegritySealOnce(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "job.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = st.Close() }()
	base := time.Date(2026, 5, 1, 10, 0, 0, 0, time.UTC)
	for _, e := range []store.Event{
		{ID: "e1", OccurredAt: base.Add(5 * time.Minute), ReceivedAt: base.Add(10 * time.Minute), InstanceID: "i1",
			Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "sa", Success: false,
			Severity: "info", SessionID: "s", SequenceNo: 1, Raw: `{}`},
		{ID: "e2", OccurredAt: base.Add(65 * time.Minute), ReceivedAt: base.Add(70 * time.Minute), InstanceID: "i1",
			Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "sa", Success: false,
			Severity: "info", SessionID: "s", SequenceNo: 2, Raw: `{}`},
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	now := base.Add(3 * time.Hour)
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	if err := runIntegritySealOnce(ctx, st, func() time.Time { return now }, log); err != nil {
		t.Fatal(err)
	}
	seals, err := st.ListIntegritySeals(ctx, "i1", nil, nil)
	if err != nil || len(seals) != 2 {
		t.Fatalf("seals = %+v, %v, want 2", seals, err)
	}
	// Running again is idempotent and does not fail.
	if err := runIntegritySealOnce(ctx, st, func() time.Time { return now }, log); err != nil {
		t.Fatal(err)
	}
	seals, _ = st.ListIntegritySeals(ctx, "i1", nil, nil)
	if len(seals) != 2 {
		t.Fatalf("after repeat seals = %d, want 2", len(seals))
	}
}
