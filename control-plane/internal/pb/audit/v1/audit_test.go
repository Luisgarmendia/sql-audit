package auditv1_test

import (
	"testing"
	"time"

	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"

	auditv1 "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
)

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
