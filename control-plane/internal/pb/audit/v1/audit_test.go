package auditv1_test

import (
	"testing"
	"time"

	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"

	auditv1 "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
)

func TestAgentLogEntryRoundTrip(t *testing.T) {
	in := &auditv1.ReportLogsBatch{
		InstanceId: "inst-1",
		Entries: []*auditv1.AgentLogEntry{
			{TimestampUnixMs: 1_764_000_000_123, Level: "warn", Target: "agent_core::client", Message: "retrying"},
			{TimestampUnixMs: 1_764_000_000_456, Level: "info", Target: "agent_core::buffer", Message: "buffer full"},
		},
	}

	b, err := proto.Marshal(in)
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	out := &auditv1.ReportLogsBatch{}
	if err := proto.Unmarshal(b, out); err != nil {
		t.Fatalf("unmarshal: %v", err)
	}
	if !proto.Equal(in, out) {
		t.Fatalf("round trip mismatch: %v != %v", in, out)
	}
	if got := out.Entries[0].GetTimestampUnixMs(); got != 1_764_000_000_123 {
		t.Fatalf("timestamp = %d", got)
	}
}

func TestReportLogsSummaryRoundTrip(t *testing.T) {
	in := &auditv1.ReportLogsSummary{Accepted: 7, Dropped: 2}
	b, err := proto.Marshal(in)
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	out := &auditv1.ReportLogsSummary{}
	if err := proto.Unmarshal(b, out); err != nil {
		t.Fatalf("unmarshal: %v", err)
	}
	if out.GetAccepted() != 7 || out.GetDropped() != 2 {
		t.Fatalf("summary = %+v", out)
	}
}

func TestAuditEventRoundTrip(t *testing.T) {
	db := "orders"
	occurred := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	in := &auditv1.AuditEvent{
		Id:           "evt-1",
		OccurredAt:   timestamppb.New(occurred),
		InstanceId:   "inst-1",
		DatabaseName: &db,
		Engine:       auditv1.Engine_ENGINE_SQL_SERVER,
		Category:     auditv1.Category_CATEGORY_LOGIN,
		Action:       "LOGIN_FAILED",
		Principal:    "sa",
		Success:      false,
		Severity:     "high",
		SessionId:    "s-1",
		SequenceNo:   42,
		Raw:          `{"k":"v"}`,
	}

	b, err := proto.Marshal(in)
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	out := &auditv1.AuditEvent{}
	if err := proto.Unmarshal(b, out); err != nil {
		t.Fatalf("unmarshal: %v", err)
	}

	if !proto.Equal(in, out) {
		t.Fatalf("round trip mismatch: %v != %v", in, out)
	}
	if out.DatabaseName == nil || *out.DatabaseName != "orders" {
		t.Fatalf("database_name lost")
	}
	if out.ClientHost != nil || out.ObjectName != nil {
		t.Fatalf("unset optional fields must stay absent")
	}
	if out.ReceivedAt != nil {
		t.Fatalf("received_at must stay unset (control plane sets it)")
	}
}
