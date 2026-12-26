package store

import (
	"context"
	"path/filepath"
	"testing"
	"time"
)

func ptrOf[T any](v T) *T { return &v }

func TestReplaceAgentAuditHealth(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "h.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	at := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	if err := s.UpsertAgent(ctx, "ag1", "i1", "1.0", at); err != nil {
		t.Fatal(err)
	}
	if err := s.UpsertAgent(ctx, "ag2", "i2", "1.0", at); err != nil {
		t.Fatal(err)
	}
	newest := at.Add(-time.Minute)
	full := AuditHealth{
		Path: "a", AuditName: "SQLAudit", Enabled: ptrOf(true), StatusDesc: ptrOf("STARTED"),
		NewestEventAt: &newest, LagSeconds: ptrOf(int64(60)), DiskFreeBytes: ptrOf(int64(5)),
		DiskTotalBytes: ptrOf(int64(10)), LastErrorCode: ptrOf(int32(33224)), LastErrorMessage: ptrOf("missing"),
		ReadingMode: ReadingModePerFile,
	}
	if err := s.ReplaceAgentAuditHealth(ctx, "ag1", []AuditHealth{full, {Path: "b"}}, at); err != nil {
		t.Fatal(err)
	}
	if err := s.ReplaceAgentAuditHealth(ctx, "ag2", []AuditHealth{{Path: "z"}}, at); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgentAuditHealth(ctx)
	if err != nil {
		t.Fatal(err)
	}
	rows := got["ag1"]
	if len(rows) != 2 || rows[0].Path != "a" || rows[1].Path != "b" {
		t.Fatalf("ag1 rows = %+v", rows)
	}
	r := rows[0]
	if r.AuditName != "SQLAudit" || *r.Enabled != true || *r.StatusDesc != "STARTED" || !r.NewestEventAt.Equal(newest) ||
		*r.LagSeconds != 60 || *r.DiskFreeBytes != 5 || *r.DiskTotalBytes != 10 || *r.LastErrorCode != 33224 ||
		*r.LastErrorMessage != "missing" || r.ReadingMode != ReadingModePerFile || !r.ReportedAt.Equal(at) {
		t.Fatalf("round trip lost data: %+v", r)
	}
	if b := rows[1]; b.Enabled != nil || b.StatusDesc != nil || b.NewestEventAt != nil || b.LagSeconds != nil ||
		b.DiskFreeBytes != nil || b.DiskTotalBytes != nil || b.LastErrorCode != nil || b.LastErrorMessage != nil ||
		b.ReadingMode != ReadingModeUnknown {
		t.Fatalf("unmeasured fields must stay nil: %+v", b)
	}

	// A new report replaces the agent's rows: path a is gone, c is new, other agents are untouched.
	later := at.Add(time.Minute)
	if err := s.ReplaceAgentAuditHealth(ctx, "ag1", []AuditHealth{{Path: "b", LagSeconds: ptrOf(int64(7)), ReadingMode: ReadingModeFullScanFallback}, {Path: "c"}}, later); err != nil {
		t.Fatal(err)
	}
	got, _ = s.ListAgentAuditHealth(ctx)
	rows = got["ag1"]
	if len(rows) != 2 || rows[0].Path != "b" || rows[1].Path != "c" || *rows[0].LagSeconds != 7 ||
		rows[0].ReadingMode != ReadingModeFullScanFallback || !rows[0].ReportedAt.Equal(later) {
		t.Fatalf("after replace ag1 rows = %+v", rows)
	}
	if len(got["ag2"]) != 1 {
		t.Fatalf("ag2 rows = %+v, want untouched", got["ag2"])
	}

	// An empty report clears the agent; a repeated path keeps the last one.
	if err := s.ReplaceAgentAuditHealth(ctx, "ag1", nil, later); err != nil {
		t.Fatal(err)
	}
	if err := s.ReplaceAgentAuditHealth(ctx, "ag2", []AuditHealth{{Path: "d", LagSeconds: ptrOf(int64(1))}, {Path: "d", LagSeconds: ptrOf(int64(2))}}, later); err != nil {
		t.Fatal(err)
	}
	got, _ = s.ListAgentAuditHealth(ctx)
	if len(got["ag1"]) != 0 || len(got["ag2"]) != 1 || *got["ag2"][0].LagSeconds != 2 {
		t.Fatalf("got = %+v", got)
	}
}

func TestAgentHealthState(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "hs.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	if got, err := s.ListAgentHealthState(ctx); err != nil || len(got) != 0 {
		t.Fatalf("empty = %+v, %v", got, err)
	}
	at := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	notified := at.Add(time.Second)
	if err := s.SaveAgentHealthState(ctx, AgentHealthState{AgentID: "ag1", Status: "warn", ChangedAt: at, NotifiedAt: &notified}); err != nil {
		t.Fatal(err)
	}
	if err := s.SaveAgentHealthState(ctx, AgentHealthState{AgentID: "ag2", Status: "ok", ChangedAt: at}); err != nil {
		t.Fatal(err)
	}
	// Upsert replaces the row of the same agent.
	later := at.Add(time.Hour)
	if err := s.SaveAgentHealthState(ctx, AgentHealthState{AgentID: "ag1", Status: "critical", ChangedAt: later}); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgentHealthState(ctx)
	if err != nil || len(got) != 2 {
		t.Fatalf("list = %+v, %v", got, err)
	}
	if g := got["ag1"]; g.Status != "critical" || !g.ChangedAt.Equal(later) || g.NotifiedAt != nil {
		t.Fatalf("ag1 = %+v", g)
	}
	if g := got["ag2"]; g.Status != "ok" || !g.ChangedAt.Equal(at) || g.NotifiedAt != nil {
		t.Fatalf("ag2 = %+v", g)
	}
}
