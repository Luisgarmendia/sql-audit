package ingest_test

import (
	"context"
	"fmt"
	"testing"
	"time"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
)

func TestHeartbeatStoresCoverageProgressAndDegradedMessage(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	oldest := now.Add(-10 * time.Hour).UnixMilli()
	progress := make([]*pb.FileProgress, 205)
	for i := range progress {
		progress[i] = &pb.FileProgress{FileName: fmt.Sprintf("f%03d", i), RowsDelivered: uint64(205 - i)}
	}
	progress = append(progress, &pb.FileProgress{FileName: "empty", RowsDelivered: 0})
	req := &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0", AuditHealth: []*pb.AuditHealth{
		{Path: "a", AuditName: "SQLAudit", AuditFiles: 3, OldestFileUnixMs: oldest,
			TotalFileBytes: 1234, MaxFileSizeBytes: 256 << 20, MaxRolloverFiles: 50,
			DegradedMessage: "2 de 5 reglas aplican; SQL Server error 191; reintento en 10 min",
			FileProgress:    progress},
	}}
	if _, err := c.Heartbeat(ctx, req); err != nil {
		t.Fatal(err)
	}
	got, err := st.ListAgentAuditHealth(ctx)
	if err != nil || len(got["inst1"]) != 1 {
		t.Fatalf("health = %+v, %v", got, err)
	}
	h := got["inst1"][0]
	if h.AuditFiles == nil || *h.AuditFiles != 3 || h.OldestFileUnixMs == nil || *h.OldestFileUnixMs != oldest ||
		h.TotalFileBytes == nil || *h.TotalFileBytes != 1234 || h.MaxFileSizeBytes == nil || *h.MaxFileSizeBytes != 256<<20 ||
		h.MaxRolloverFiles == nil || *h.MaxRolloverFiles != 50 ||
		h.DegradedMessage == nil || *h.DegradedMessage != "2 de 5 reglas aplican; SQL Server error 191; reintento en 10 min" {
		t.Fatalf("stored health = %+v", h)
	}
	// Degraded exclusions use their own field, never the critical read error fields.
	if h.LastErrorCode != nil || h.LastErrorMessage != nil {
		t.Fatalf("degraded message leaked into last_error_*: %+v", h)
	}
	counts, err := st.ListAgentFileCounts(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if len(counts) != 200 {
		t.Fatalf("file counts = %d, want cap 200", len(counts))
	}
	seen := map[string]int64{}
	for _, fc := range counts {
		seen[fc.FileName] = fc.RowsDelivered
	}
	if _, ok := seen["f000"]; !ok {
		t.Fatal("first reported file missing")
	}
	if _, ok := seen["f199"]; !ok {
		t.Fatal("file within the 200 cap missing")
	}
	if _, ok := seen["f200"]; ok {
		t.Fatal("file beyond the 200 cap was stored")
	}
	if _, ok := seen["empty"]; ok {
		t.Fatal("zero-row file was stored")
	}

	// The next heartbeat replaces the instance counts and clears them when absent.
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0", AuditHealth: []*pb.AuditHealth{
		{Path: "a", FileProgress: []*pb.FileProgress{{FileName: "only", RowsDelivered: 4}}},
	}}); err != nil {
		t.Fatal(err)
	}
	counts, _ = st.ListAgentFileCounts(ctx, "inst1")
	if len(counts) != 1 || counts[0].FileName != "only" || counts[0].RowsDelivered != 4 {
		t.Fatalf("counts after replace = %+v", counts)
	}
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "0.9.0"}); err != nil {
		t.Fatal(err)
	}
	counts, _ = st.ListAgentFileCounts(ctx, "inst1")
	if len(counts) != 0 {
		t.Fatalf("heartbeat without progress must clear counts, got %+v", counts)
	}
}

func TestHeartbeatLongDegradedMessageIsBounded(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	long := make([]byte, 600)
	for i := range long {
		long[i] = 'x'
	}
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditHealth: []*pb.AuditHealth{{
		Path: "a", DegradedMessage: string(long),
	}}}); err != nil {
		t.Fatal(err)
	}
	got, _ := st.ListAgentAuditHealth(ctx)
	msg := got["inst1"][0].DegradedMessage
	if msg == nil || len(*msg) > 512 {
		t.Fatalf("degraded message length = %v, want <= 512", msg)
	}
	if got["inst1"][0].LastErrorMessage != nil || got["inst1"][0].LastErrorCode != nil {
		t.Fatal("degraded message must not set last_error_*")
	}
}

func TestHeartbeatCoverageTimestampsZeroStoredAbsent(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditHealth: []*pb.AuditHealth{{
		Path: "a", AuditFiles: 0, OldestFileUnixMs: 0, TotalFileBytes: 0, MaxFileSizeBytes: 0, MaxRolloverFiles: 0,
	}}}); err != nil {
		t.Fatal(err)
	}
	got, _ := st.ListAgentAuditHealth(ctx)
	h := got["inst1"][0]
	if h.AuditFiles != nil || h.OldestFileUnixMs != nil || h.TotalFileBytes != nil ||
		h.MaxFileSizeBytes != nil || h.MaxRolloverFiles != nil || h.DegradedMessage != nil {
		t.Fatalf("zero/empty extended fields must remain absent: %+v", h)
	}
}
