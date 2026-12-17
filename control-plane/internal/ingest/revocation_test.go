package ingest_test

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

// allThreeRPCs calls Heartbeat, FetchConfig and ReportEvents with the claimed
// instance and returns the gRPC code of each.
func allThreeRPCs(ctx context.Context, c pb.AuditServiceClient, instance string) (hb, fc, re codes.Code) {
	_, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: instance, AgentVersion: "1.0.0"})
	hb = status.Code(err)
	_, err = c.FetchConfig(ctx, &pb.FetchConfigRequest{InstanceId: instance})
	fc = status.Code(err)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		return hb, fc, status.Code(err)
	}
	e := ev("rev-"+instance, 1)
	e.InstanceId = instance
	_ = stream.Send(e)
	_, err = stream.CloseAndRecv()
	return hb, fc, status.Code(err)
}

func seedInstance(t *testing.T, env mtlsEnv, id string) {
	t.Helper()
	if err := env.st.SaveInstance(context.Background(), store.InstanceRecord{ID: id, Name: id, Engine: "sqlserver", Host: "h", Port: 1433}); err != nil {
		t.Fatal(err)
	}
}

func TestMTLSRevokedCertIsDeniedOnAllRPCsAndStoresNothing(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	certPEM, keyPEM, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	if hb, fc, re := allThreeRPCs(ctx, c, "inst1"); hb != codes.OK || fc != codes.OK || re != codes.OK {
		t.Fatalf("before revoke: %v %v %v, want all OK", hb, fc, re)
	}
	if err := env.st.RevokeInstance(ctx, "inst1", "stolen", time.Now()); err != nil {
		t.Fatal(err)
	}
	before, _ := env.st.QueryByInstance(ctx, "inst1", 100)
	agentBefore, err := env.st.GetAgent(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	hb, fc, re := allThreeRPCs(ctx, c, "inst1")
	for name, got := range map[string]codes.Code{"Heartbeat": hb, "FetchConfig": fc, "ReportEvents": re} {
		if got != codes.PermissionDenied {
			t.Errorf("%s with revoked cert: code %v, want PermissionDenied", name, got)
		}
	}
	after, _ := env.st.QueryByInstance(ctx, "inst1", 100)
	if len(after) != len(before) {
		t.Fatalf("revoked cert stored events: %d -> %d", len(before), len(after))
	}
	agentAfter, err := env.st.GetAgent(ctx, "inst1")
	if err != nil || !agentAfter.LastSeenAt.Equal(agentBefore.LastSeenAt) {
		t.Fatalf("revoked cert touched the agent: %+v -> %+v (%v)", agentBefore, agentAfter, err)
	}
	logs := env.logs.String()
	if !strings.Contains(logs, "revoked client certificate rejected") || !strings.Contains(logs, "inst1") {
		t.Fatalf("missing revoked log line: %s", logs)
	}
	if n := strings.Count(logs, "revoked client certificate rejected"); n != 1 {
		t.Fatalf("revoked log lines = %d, want once per connection", n)
	}
	if strings.Contains(logs, "PRIVATE KEY") {
		t.Fatal("key material in logs")
	}
}

func TestMTLSLegacyUnregisteredCertAcceptedThenRejectedAfterIdentityRevoke(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "legacy")
	// A certificate issued before the registry existed: the recorder discards it.
	certPEM, keyPEM, err := env.ca.IssueClientCert(ctx, discardRecorder{}, "legacy")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	for i := 0; i < 2; i++ {
		if hb, fc, re := allThreeRPCs(ctx, c, "legacy"); hb != codes.OK || fc != codes.OK || re != codes.OK {
			t.Fatalf("legacy cert before revoke: %v %v %v, want all OK", hb, fc, re)
		}
	}
	logs := env.logs.String()
	if n := strings.Count(logs, "unregistered certificate"); n != 1 {
		t.Fatalf("unregistered log lines = %d, want 1 per serial: %s", n, logs)
	}
	if err := env.st.RevokeInstance(ctx, "legacy", "decommissioned", time.Now()); err != nil {
		t.Fatal(err)
	}
	if hb, fc, re := allThreeRPCs(ctx, c, "legacy"); hb != codes.PermissionDenied || fc != codes.PermissionDenied || re != codes.PermissionDenied {
		t.Fatalf("legacy cert after revoke: %v %v %v, want all PermissionDenied", hb, fc, re)
	}
}

func TestMTLSRePrepareAfterRevokeIssuesWorkingCertOldStaysRejected(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	oldCert, oldKey, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if err := env.st.RevokeInstance(ctx, "inst1", "rotate", time.Now()); err != nil {
		t.Fatal(err)
	}
	newCert, newKey, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if hb, _, _ := allThreeRPCs(ctx, env.dial(t, env.ca.CertPEM(), newCert, newKey), "inst1"); hb != codes.OK {
		t.Fatalf("fresh cert Heartbeat = %v, want OK", hb)
	}
	if hb, fc, re := allThreeRPCs(ctx, env.dial(t, env.ca.CertPEM(), oldCert, oldKey), "inst1"); hb != codes.PermissionDenied || fc != codes.PermissionDenied || re != codes.PermissionDenied {
		t.Fatalf("old cert: %v %v %v, want all PermissionDenied", hb, fc, re)
	}
}

func TestMTLSLegacyRevocationIsStickyAfterRePrepare(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "legacy")
	legacyCert, legacyKey, err := env.ca.IssueClientCert(ctx, discardRecorder{}, "legacy")
	if err != nil {
		t.Fatal(err)
	}
	legacy := env.dial(t, env.ca.CertPEM(), legacyCert, legacyKey)
	if hb, _, _ := allThreeRPCs(ctx, legacy, "legacy"); hb != codes.OK {
		t.Fatalf("legacy cert before revoke: %v, want OK", hb)
	}
	if err := env.st.RevokeInstance(ctx, "legacy", "decommissioned", time.Now()); err != nil {
		t.Fatal(err)
	}
	newCert, newKey, err := env.ca.IssueClientCert(ctx, env.st, "legacy")
	if err != nil {
		t.Fatal(err)
	}
	if hb, fc, re := allThreeRPCs(ctx, env.dial(t, env.ca.CertPEM(), newCert, newKey), "legacy"); hb != codes.OK || fc != codes.OK || re != codes.OK {
		t.Fatalf("re-prepared cert: %v %v %v, want all OK", hb, fc, re)
	}
	if hb, fc, re := allThreeRPCs(ctx, legacy, "legacy"); hb != codes.PermissionDenied || fc != codes.PermissionDenied || re != codes.PermissionDenied {
		t.Fatalf("legacy cert after re-prepare: %v %v %v, want all PermissionDenied", hb, fc, re)
	}
}

func TestMTLSRevocationAppliesToOpenReportEventsStream(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	certPEM, keyPEM, err := env.ca.IssueClientCert(ctx, env.st, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	const batch = 500 // one full store batch is flushed by the server
	for i := 0; i < batch; i++ {
		if err := stream.Send(ev(fmt.Sprintf("a-%d", i), uint64(i+1))); err != nil {
			t.Fatal(err)
		}
	}
	stored := func() int {
		evs, err := env.st.QueryByInstance(ctx, "inst1", 5000)
		if err != nil {
			t.Fatal(err)
		}
		return len(evs)
	}
	for deadline := time.Now().Add(10 * time.Second); stored() < batch; {
		if time.Now().After(deadline) {
			t.Fatalf("first batch not stored: %d", stored())
		}
		time.Sleep(20 * time.Millisecond)
	}
	if err := env.st.RevokeInstance(ctx, "inst1", "stolen", time.Now()); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < batch; i++ {
		if err := stream.Send(ev(fmt.Sprintf("b-%d", i), uint64(batch+i+1))); err != nil {
			break // the server already closed the stream
		}
	}
	if _, err := stream.CloseAndRecv(); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("stream after revoke: %v, want PermissionDenied", err)
	}
	if n := stored(); n != batch {
		t.Fatalf("stored events = %d, want %d (nothing from the revoked batch)", n, batch)
	}
}

type discardRecorder struct{}

func (discardRecorder) RecordCertificate(context.Context, store.IssuedCert) error { return nil }
