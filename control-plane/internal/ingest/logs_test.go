package ingest_test

import (
	"context"
	"errors"
	"io"
	"strings"
	"testing"
	"time"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

func logEntry(ts int64, level, message string) *pb.AgentLogEntry {
	return &pb.AgentLogEntry{TimestampUnixMs: ts, Level: level, Target: "agent_core::test", Message: message}
}

func sendLogs(ctx context.Context, c pb.AuditServiceClient, batches ...*pb.ReportLogsBatch) (*pb.ReportLogsSummary, error) {
	stream, err := c.ReportLogs(ctx)
	if err != nil {
		return nil, err
	}
	// EOF means the server ended the stream; CloseAndRecv has the status.
	for _, batch := range batches {
		if err := stream.Send(batch); errors.Is(err, io.EOF) {
			break
		} else if err != nil {
			return nil, err
		}
	}
	return stream.CloseAndRecv()
}

func TestReportLogsStoresValidEntriesAndCountsDropped(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	summary, err := sendLogs(ctx, c,
		&pb.ReportLogsBatch{InstanceId: "inst1", Entries: []*pb.AgentLogEntry{
			logEntry(1000, "INFO", "connected"),
			logEntry(2000, "WARN", "retrying"),
		}},
		&pb.ReportLogsBatch{InstanceId: "inst1", Entries: []*pb.AgentLogEntry{
			logEntry(3000, "bogus", "bad level"),
			logEntry(4000, "error", ""),
			logEntry(5000, "debug", "ok"),
		}},
	)
	if err != nil {
		t.Fatal(err)
	}
	if summary.Accepted != 3 || summary.Dropped != 2 {
		t.Fatalf("summary = %+v, want accepted 3 dropped 2", summary)
	}
	got, total, err := st.QueryLogs(ctx, store.LogFilter{InstanceID: "inst1"})
	if err != nil {
		t.Fatal(err)
	}
	if total != 3 || len(got) != 3 {
		t.Fatalf("stored %d logs (total %d), want 3", len(got), total)
	}
	if got[0].Level != "debug" || got[2].Level != "info" {
		t.Fatalf("levels = %q..%q, want normalized lowercase", got[0].Level, got[2].Level)
	}
	if !got[0].ReceivedAt.Equal(now) {
		t.Fatalf("received_at = %v, want %v", got[0].ReceivedAt, now)
	}
}

func TestReportLogsRejectsMissingOrMismatchedInstance(t *testing.T) {
	ctx := context.Background()
	c, _ := setup(t)
	if _, err := sendLogs(ctx, c, &pb.ReportLogsBatch{Entries: []*pb.AgentLogEntry{logEntry(1, "info", "x")}}); status.Code(err) != codes.InvalidArgument {
		t.Fatalf("empty instance: %v, want InvalidArgument", err)
	}
	if _, err := sendLogs(ctx, c,
		&pb.ReportLogsBatch{InstanceId: "inst1", Entries: []*pb.AgentLogEntry{logEntry(1, "info", "x")}},
		&pb.ReportLogsBatch{InstanceId: "inst2", Entries: []*pb.AgentLogEntry{logEntry(2, "info", "y")}},
	); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("changing instance: %v, want PermissionDenied", err)
	}
}

func TestReportLogsBoundsMessagesAndBatches(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	long := strings.Repeat("á", 10_000)
	if _, err := sendLogs(ctx, c, &pb.ReportLogsBatch{InstanceId: "inst1", Entries: []*pb.AgentLogEntry{
		logEntry(1, "info", long),
	}}); err != nil {
		t.Fatal(err)
	}
	got, _, err := st.QueryLogs(ctx, store.LogFilter{InstanceID: "inst1"})
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 1 || len(got[0].Message) > 9*1024 {
		t.Fatalf("message not bounded: %d bytes", len(got[0].Message))
	}
	if !strings.HasSuffix(got[0].Message, "[truncated]") {
		t.Fatalf("truncated message has no marker: %q", got[0].Message[len(got[0].Message)-20:])
	}
}

func TestReportLogsRevokedCertIsDeniedAndStoresNothing(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	certPEM, keyPEM, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	batch := &pb.ReportLogsBatch{InstanceId: "inst1", Entries: []*pb.AgentLogEntry{logEntry(1, "info", "before")}}
	if _, err := sendLogs(ctx, c, batch); err != nil {
		t.Fatalf("before revoke: %v", err)
	}
	if err := env.st.RevokeInstance(ctx, "inst1", "stolen", time.Now()); err != nil {
		t.Fatal(err)
	}
	before, _, err := env.st.QueryLogs(ctx, store.LogFilter{InstanceID: "inst1"})
	if err != nil {
		t.Fatal(err)
	}
	batch.Entries[0].Message = "after"
	if _, err := sendLogs(ctx, endedFirst{c}, batch); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("revoked cert: %v, want PermissionDenied", err)
	}
	after, _, err := env.st.QueryLogs(ctx, store.LogFilter{InstanceID: "inst1"})
	if err != nil {
		t.Fatal(err)
	}
	if len(after) != len(before) {
		t.Fatalf("revoked cert stored logs: %d -> %d", len(before), len(after))
	}
}

func TestReportLogsPrunesExpiredStoredLogs(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	old := now.Add(-31 * 24 * time.Hour)
	if _, err := st.InsertAgentLogs(ctx, "inst1", []store.AgentLog{
		{TimestampUnixMs: 1, Level: "info", Target: "t", Message: "expired"},
	}, old); err != nil {
		t.Fatal(err)
	}
	if _, err := sendLogs(ctx, c, &pb.ReportLogsBatch{InstanceId: "inst1", Entries: []*pb.AgentLogEntry{
		logEntry(now.UnixMilli(), "info", "fresh"),
	}}); err != nil {
		t.Fatal(err)
	}
	got, total, err := st.QueryLogs(ctx, store.LogFilter{InstanceID: "inst1"})
	if err != nil {
		t.Fatal(err)
	}
	if total != 1 || len(got) != 1 || got[0].Message != "fresh" {
		t.Fatalf("kept %d logs (total %d): %+v, want only the fresh one", len(got), total, got)
	}
}
