package ingest_test

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"unicode/utf8"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
)

func TestHeartbeatPersistsAuditSpecState(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	code := int32(229)
	msg := "denied"
	req := &pb.HeartbeatRequest{InstanceId: "inst1", AuditSpecState: &pb.AuditSpecState{
		ServerSpecs: []*pb.ServerAuditSpec{{Name: "SqlAuditPlatform_Server", Enabled: true, ActionGroups: []string{"A", "B"}}},
		DatabaseSpecs: []*pb.DatabaseAuditSpec{{Database: "master", Name: "SqlAuditPlatform_DB", Enabled: true,
			Details: []*pb.DatabaseAuditSpecDetail{{AuditActionName: "EXECUTE", Class: "OBJECT", Schema: "sys", Object: "xp_cmdshell"}}}},
		ConfigErrorCode: &code, ConfigErrorMessage: &msg,
	}}
	if _, err := c.Heartbeat(ctx, req); err != nil {
		t.Fatal(err)
	}
	got, err := st.ListAgentSpecState(ctx)
	if err != nil || len(got) != 1 {
		t.Fatalf("states = %+v, %v", got, err)
	}
	s := got["inst1"]
	if !s.ReportedAt.Equal(now) || len(s.ServerSpecs) != 1 || s.ServerSpecs[0].Name != "SqlAuditPlatform_Server" || !s.ServerSpecs[0].Enabled ||
		len(s.ServerSpecs[0].ActionGroups) != 2 || len(s.DatabaseSpecs) != 1 || s.DatabaseSpecs[0].Database != "master" ||
		s.DatabaseSpecs[0].Details[0].ActionName != "EXECUTE" || s.DatabaseSpecs[0].Details[0].Class != "OBJECT" ||
		s.DatabaseSpecs[0].Details[0].Schema != "sys" || s.DatabaseSpecs[0].Details[0].Object != "xp_cmdshell" || *s.ConfigErrorCode != 229 || *s.ConfigErrorMessage != "denied" {
		t.Fatalf("state = %+v", s)
	}

	// A heartbeat without spec state (older agent, or before the first collection) keeps the last one.
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1"}); err != nil {
		t.Fatal(err)
	}
	got, _ = st.ListAgentSpecState(ctx)
	if len(got["inst1"].ServerSpecs) != 1 {
		t.Fatalf("state after a heartbeat without spec state = %+v", got)
	}
}

func TestHeartbeatNeverStoresSpecStateForOlderAgents(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1"}); err != nil {
		t.Fatal(err)
	}
	if got, err := st.ListAgentSpecState(ctx); err != nil || len(got) != 0 {
		t.Fatalf("states = %+v, %v", got, err)
	}
}

func TestHeartbeatBoundsUntrustedAuditSpecState(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	big := strings.Repeat("é", 500) // 1000 bytes
	manyGroups := make([]string, 200)
	for i := range manyGroups {
		manyGroups[i] = fmt.Sprintf("G%03d", i)
	}
	servers := make([]*pb.ServerAuditSpec, 20)
	for i := range servers {
		servers[i] = &pb.ServerAuditSpec{Name: big, ActionGroups: manyGroups}
	}
	details := make([]*pb.DatabaseAuditSpecDetail, 300)
	for i := range details {
		details[i] = &pb.DatabaseAuditSpecDetail{AuditActionName: big, Class: big, Schema: big, Object: big}
	}
	dbs := make([]*pb.DatabaseAuditSpec, 600)
	for i := range dbs {
		dbs[i] = &pb.DatabaseAuditSpec{Database: "d", Name: "n"}
	}
	dbs[0] = &pb.DatabaseAuditSpec{Database: big, Name: big, Details: details}
	errMsg := strings.Repeat("x", 3000)
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditSpecState: &pb.AuditSpecState{
		ServerSpecs: servers, DatabaseSpecs: dbs, ConfigErrorMessage: &errMsg}}); err != nil {
		t.Fatal(err)
	}
	got, err := st.ListAgentSpecState(ctx)
	if err != nil {
		t.Fatal(err)
	}
	s := got["inst1"]
	if len(s.ServerSpecs) != 16 || len(s.ServerSpecs[0].ActionGroups) != 128 || len(s.DatabaseSpecs) != 512 || len(s.DatabaseSpecs[0].Details) != 256 {
		t.Fatalf("counts = %d servers, %d groups, %d dbs, %d details", len(s.ServerSpecs), len(s.ServerSpecs[0].ActionGroups),
			len(s.DatabaseSpecs), len(s.DatabaseSpecs[0].Details))
	}
	d := s.DatabaseSpecs[0]
	for _, v := range []string{s.ServerSpecs[0].Name, d.Database, d.Name, d.Details[0].ActionName, d.Details[0].Class, d.Details[0].Schema, d.Details[0].Object, *s.ConfigErrorMessage} {
		if !utf8.ValidString(v) || len(v) > 2048 {
			t.Fatalf("unbounded or invalid string of %d bytes", len(v))
		}
	}
	if len(s.ServerSpecs[0].Name) != 256 || len(d.Details[0].Class) != 32 || len(*s.ConfigErrorMessage) != 2048 {
		t.Fatalf("lengths name=%d class=%d err=%d", len(s.ServerSpecs[0].Name), len(d.Details[0].Class), len(*s.ConfigErrorMessage))
	}
}

func TestHeartbeatKeepsPlatformSpecsBeforeCapsAndFlagsTruncation(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	servers := make([]*pb.ServerAuditSpec, 20)
	for i := range servers {
		servers[i] = &pb.ServerAuditSpec{Name: fmt.Sprintf("Other%02d", i), Enabled: true}
	}
	servers[19] = &pb.ServerAuditSpec{Name: "SqlAuditPlatform_Server", Enabled: true, ActionGroups: []string{"A"}}
	dbs := make([]*pb.DatabaseAuditSpec, 600)
	for i := range dbs {
		dbs[i] = &pb.DatabaseAuditSpec{Database: "d", Name: fmt.Sprintf("Other%03d", i)}
	}
	dbs[599] = &pb.DatabaseAuditSpec{Database: "master", Name: "SqlAuditPlatform_DB", Enabled: true}
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditSpecState: &pb.AuditSpecState{
		ServerSpecs: servers, DatabaseSpecs: dbs}}); err != nil {
		t.Fatal(err)
	}
	got, err := st.ListAgentSpecState(ctx)
	if err != nil {
		t.Fatal(err)
	}
	s := got["inst1"]
	if len(s.ServerSpecs) != 16 || s.ServerSpecs[0].Name != "SqlAuditPlatform_Server" || len(s.ServerSpecs[0].ActionGroups) != 1 {
		t.Fatalf("server specs = %+v", s.ServerSpecs)
	}
	if len(s.DatabaseSpecs) != 512 || s.DatabaseSpecs[0].Name != "SqlAuditPlatform_DB" {
		t.Fatalf("database specs = %d, first %q", len(s.DatabaseSpecs), s.DatabaseSpecs[0].Name)
	}
	if !s.Truncated {
		t.Fatal("truncated = false after caps were hit")
	}
}

func TestHeartbeatTruncatedFlag(t *testing.T) {
	ctx := context.Background()
	for _, tc := range []struct {
		name string
		in   *pb.AuditSpecState
		want bool
	}{
		{"within caps", &pb.AuditSpecState{ServerSpecs: []*pb.ServerAuditSpec{{Name: "SqlAuditPlatform_Server"}}}, false},
		{"agent flag is kept", &pb.AuditSpecState{Truncated: true}, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			c, st := setup(t)
			if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditSpecState: tc.in}); err != nil {
				t.Fatal(err)
			}
			got, _ := st.ListAgentSpecState(ctx)
			if got["inst1"].Truncated != tc.want {
				t.Fatalf("truncated = %v, want %v", got["inst1"].Truncated, tc.want)
			}
		})
	}
}
