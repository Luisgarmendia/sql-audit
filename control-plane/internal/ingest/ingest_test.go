package ingest_test

import (
	"context"
	"database/sql"
	"encoding/hex"
	"fmt"
	"io"
	"log/slog"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/grpc/test/bufconn"
	"google.golang.org/protobuf/types/known/timestamppb"

	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

var now = time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)

func setup(t *testing.T) (pb.AuditServiceClient, *store.Store) {
	t.Helper()
	return setupWith(t, true)
}

// setupWith serves over bufconn without TLS; allowInsecure sets the server's plaintext opt-in.
func setupWith(t *testing.T, allowInsecure bool, extra ...ingest.Option) (pb.AuditServiceClient, *store.Store) {
	t.Helper()
	return setupWithLogger(t, allowInsecure, io.Discard, extra...)
}

// setupWithLogger is setupWith writing the server log to logs.
func setupWithLogger(t *testing.T, allowInsecure bool, logs io.Writer, extra ...ingest.Option) (pb.AuditServiceClient, *store.Store) {
	t.Helper()
	c, st, _ := setupWithPath(t, allowInsecure, logs, extra...)
	return c, st
}

// setupWithPath is setupWithLogger also returning the database path for tests
// that inspect persisted columns not exposed by the store read views.
func setupWithPath(t *testing.T, allowInsecure bool, logs io.Writer, extra ...ingest.Option) (pb.AuditServiceClient, *store.Store, string) {
	t.Helper()
	var opts []ingest.Option
	if allowInsecure {
		opts = append(opts, ingest.AllowInsecure())
	}
	opts = append(opts, extra...)
	path := filepath.Join(t.TempDir(), "i.db")
	st, err := store.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	lis := bufconn.Listen(1 << 20)
	srv := grpc.NewServer()
	pb.RegisterAuditServiceServer(srv, ingest.NewServer(st, slog.New(slog.NewTextHandler(logs, nil)), func() time.Time { return now }, opts...))
	go func() { _ = srv.Serve(lis) }()
	conn, err := grpc.NewClient("passthrough:///bufnet",
		grpc.WithContextDialer(func(context.Context, string) (net.Conn, error) { return lis.Dial() }),
		grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close(); srv.Stop(); _ = st.Close() })
	return pb.NewAuditServiceClient(conn), st, path
}

func ev(id string, seq uint64) *pb.AuditEvent {
	return &pb.AuditEvent{
		Id: id, OccurredAt: timestamppb.New(now.Add(-time.Hour)), InstanceId: "inst1",
		Engine: pb.Engine_ENGINE_SQL_SERVER, Category: pb.Category_CATEGORY_LOGIN,
		Action: "LOGIN_FAILED", Principal: "sa", SequenceNo: seq, Severity: "high", Raw: "{}",
	}
}

func TestReportEvents(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	bad := ev("bad", 9)
	bad.Category = pb.Category_CATEGORY_UNSPECIFIED
	for _, e := range []*pb.AuditEvent{ev("e1", 1), ev("e2", 2), ev("e1", 1), bad} {
		if err := stream.Send(e); err != nil {
			t.Fatal(err)
		}
	}
	sum, err := stream.CloseAndRecv()
	if err != nil {
		t.Fatal(err)
	}
	if sum.Accepted != 3 || sum.Rejected != 1 {
		t.Fatalf("summary accepted=%d rejected=%d, want 3/1", sum.Accepted, sum.Rejected)
	}
	got, err := st.QueryByInstance(ctx, "inst1", 10)
	if err != nil {
		t.Fatal(err)
	}
	var ids []string
	for _, e := range got {
		ids = append(ids, e.ID)
		if !e.ReceivedAt.Equal(now) || e.Category != "login" || e.Engine != "sql_server" {
			t.Fatalf("unexpected stored event %+v", e)
		}
	}
	slices.Sort(ids)
	if !slices.Equal(ids, []string{"e1", "e2"}) {
		t.Fatalf("stored ids = %v, want [e1 e2]", ids)
	}
}

func TestHeartbeat(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.2.3"}); err != nil {
		t.Fatal(err)
	}
	a, err := st.GetAgent(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if a.Status != "online" || a.InstanceID != "inst1" || a.Version != "1.2.3" || !a.LastSeenAt.Equal(now) {
		t.Fatalf("unexpected agent %+v", a)
	}
	_, err = c.Heartbeat(ctx, &pb.HeartbeatRequest{})
	if status.Code(err) != codes.InvalidArgument {
		t.Fatalf("empty instance: code %v, want InvalidArgument", status.Code(err))
	}
}

func TestFetchConfig(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	for _, inst := range []store.InstanceRecord{
		{ID: "login-admin", Name: "login-admin", Engine: "sqlserver", Host: "h", Port: 1433, Categories: "login,admin"},
		{ID: "all", Name: "all", Engine: "sqlserver", Host: "h", Port: 1433},
		{ID: "unknown", Name: "unknown", Engine: "sqlserver", Host: "h", Port: 1433, Categories: "login,bogus,admin"},
	} {
		if err := st.CreateInstance(ctx, inst); err != nil {
			t.Fatal(err)
		}
	}
	tests := []struct {
		name     string
		req      *pb.FetchConfigRequest
		want     []pb.Category
		wantCode codes.Code
	}{
		{"stored categories in order", &pb.FetchConfigRequest{InstanceId: "login-admin"}, []pb.Category{pb.Category_CATEGORY_LOGIN, pb.Category_CATEGORY_ADMIN}, codes.OK},
		{"empty csv means all categories", &pb.FetchConfigRequest{InstanceId: "all"}, nil, codes.OK},
		{"unknown csv values are skipped", &pb.FetchConfigRequest{InstanceId: "unknown"}, []pb.Category{pb.Category_CATEGORY_LOGIN, pb.Category_CATEGORY_ADMIN}, codes.OK},
		{"missing instance keeps returning a config", &pb.FetchConfigRequest{InstanceId: "absent"}, nil, codes.OK},
		{"missing instance id is invalid", &pb.FetchConfigRequest{}, nil, codes.InvalidArgument},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			cfg, err := c.FetchConfig(ctx, tt.req)
			if got := status.Code(err); got != tt.wantCode {
				t.Fatalf("code = %v (%v), want %v", got, err, tt.wantCode)
			}
			if tt.wantCode == codes.OK && !slices.Equal(cfg.Categories, tt.want) {
				t.Fatalf("categories = %v, want %v", cfg.Categories, tt.want)
			}
		})
	}
}

func TestFetchConfigLogsUnknownCategoryOnce(t *testing.T) {
	ctx := context.Background()
	logs := &lockedBuf{}
	c, st := setupWithLogger(t, true, logs)
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "inst1", Name: "inst1", Engine: "sqlserver", Host: "h", Port: 1433, Categories: "login,bogus,bogus"}); err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 2; i++ {
		if _, err := c.FetchConfig(ctx, &pb.FetchConfigRequest{InstanceId: "inst1"}); err != nil {
			t.Fatal(err)
		}
	}
	if n := strings.Count(logs.String(), "unknown instance category"); n != 1 {
		t.Fatalf("unknown category log lines = %d, want 1", n)
	}
}

func TestReportEventsMapsRecoveredAndSourceKey(t *testing.T) {
	ctx := context.Background()
	c, st, path := setupWithPath(t, true, io.Discard)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	pos1 := `{"file_name":"audit_01.sqlaudit","audit_file_offset":10,"sequence_number":1}`
	pos2 := `{"file_name":"audit_01.sqlaudit","audit_file_offset":20,"sequence_number":2}`
	normal := ev("norm1", 1)
	normal.Raw = pos1
	recDup := ev("recdup", 2)
	recDup.Raw = pos1
	recDup.Recovered = true
	recNew := ev("rec1", 3)
	recNew.Raw = pos2
	recNew.Recovered = true
	for _, e := range []*pb.AuditEvent{normal, recDup, recNew} {
		if err := stream.Send(e); err != nil {
			t.Fatal(err)
		}
	}
	sum, err := stream.CloseAndRecv()
	if err != nil {
		t.Fatal(err)
	}
	if sum.Accepted != 3 || sum.Rejected != 0 {
		t.Fatalf("summary accepted=%d rejected=%d, want 3/0", sum.Accepted, sum.Rejected)
	}
	stored, err := st.QueryByInstance(ctx, "inst1", 10)
	if err != nil || len(stored) != 2 {
		t.Fatalf("stored = %+v, err %v; want 2 rows", stored, err)
	}
	db, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(15000)")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	fileHex := hex.EncodeToString([]byte("audit_01.sqlaudit"))
	wantKeys := map[string]struct {
		recovered int
		key       string
	}{
		"norm1": {0, "p:" + fileHex + ":10:1"},
		"rec1":  {1, "p:" + fileHex + ":20:2"},
	}
	rows, err := db.Query(`SELECT id, recovered, source_key FROM audit_events ORDER BY id`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	got := map[string]struct {
		recovered int
		key       string
	}{}
	for rows.Next() {
		var id, key string
		var recovered int
		if err := rows.Scan(&id, &recovered, &key); err != nil {
			t.Fatal(err)
		}
		got[id] = struct {
			recovered int
			key       string
		}{recovered, key}
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if len(got) != len(wantKeys) {
		t.Fatalf("stored recovery rows = %+v, want %+v", got, wantKeys)
	}
	for id, want := range wantKeys {
		if got[id] != want {
			t.Fatalf("event %s recovery = %+v, want %+v", id, got[id], want)
		}
	}
}

func TestReportEventsStoresApplicationName(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	withApp := ev("app1", 1)
	app := "SSMS - Query"
	withApp.ApplicationName = &app
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range []*pb.AuditEvent{withApp, ev("app2", 2)} {
		if err := stream.Send(e); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := stream.CloseAndRecv(); err != nil {
		t.Fatal(err)
	}
	for id, want := range map[string]*string{"app1": &app, "app2": nil} {
		got, err := st.EventByID(ctx, id)
		if err != nil {
			t.Fatal(err)
		}
		if (got.ApplicationName == nil) != (want == nil) || (want != nil && *got.ApplicationName != *want) {
			t.Fatalf("event %s application_name = %v, want %v", id, got.ApplicationName, want)
		}
	}
}

func TestReportEventsStoresStatement(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	withStatement := ev("stmt1", 1)
	statement := "DROP TABLE dbo.Clientes"
	withStatement.Statement = &statement
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range []*pb.AuditEvent{withStatement, ev("stmt2", 2)} {
		if err := stream.Send(e); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := stream.CloseAndRecv(); err != nil {
		t.Fatal(err)
	}
	for id, want := range map[string]*string{"stmt1": &statement, "stmt2": nil} {
		got, err := st.EventByID(ctx, id)
		if err != nil {
			t.Fatal(err)
		}
		if (got.Statement == nil) != (want == nil) || (want != nil && *got.Statement != *want) {
			t.Fatalf("event %s statement = %v, want %v", id, got.Statement, want)
		}
	}
}

func TestFetchConfigReturnsEffectiveExclusions(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "inst1", Name: "inst1", Engine: "sqlserver", Host: "h", Port: 1433, Categories: "dml"}); err != nil {
		t.Fatal(err)
	}
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "other", Name: "other", Engine: "sqlserver", Host: "h", Port: 1433}); err != nil {
		t.Fatal(err)
	}
	inst1, other := "inst1", "other"
	mk := func(scope string, inst *string, field, pattern string, enabled bool) store.ExclusionRule {
		r, err := st.CreateExclusion(ctx, store.ExclusionRule{Scope: scope, InstanceID: inst, Field: field, Pattern: pattern, Enabled: enabled}, now)
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	g := mk(store.ExclusionScopeGlobal, nil, "principal", "svc_*", true)
	i := mk(store.ExclusionScopeInstance, &inst1, "application", "Monitor?", true)
	mk(store.ExclusionScopeGlobal, nil, "action", "OFF", false)
	mk(store.ExclusionScopeInstance, &inst1, "database", "off", false)
	mk(store.ExclusionScopeInstance, &other, "object", "other_*", true)

	cfg, err := c.FetchConfig(ctx, &pb.FetchConfigRequest{InstanceId: "inst1"})
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, r := range cfg.Exclusions {
		got = append(got, r.Id+"|"+r.Field+"|"+r.Pattern)
	}
	want := []string{g.ID + "|principal|svc_*", i.ID + "|application|Monitor?"}
	if !slices.Equal(got, want) {
		t.Fatalf("exclusions = %v, want %v", got, want)
	}
	if cfg.ConfigRefreshSeconds != 60 {
		t.Fatalf("config_refresh_seconds = %d, want 60", cfg.ConfigRefreshSeconds)
	}
	if want := []pb.Category{pb.Category_CATEGORY_DML}; !slices.Equal(cfg.Categories, want) {
		t.Fatalf("categories = %v, want %v", cfg.Categories, want)
	}
}

func TestReportEventsRefreshesAgentLiveness(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	// Age the agent, then stream events: last_seen_at must move to the injected clock.
	if err := st.UpsertAgent(ctx, "inst1", "inst1", "1.2.3", now.Add(-time.Hour)); err != nil {
		t.Fatal(err)
	}
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := stream.Send(ev("e1", 1)); err != nil {
		t.Fatal(err)
	}
	if _, err := stream.CloseAndRecv(); err != nil {
		t.Fatal(err)
	}
	a, err := st.GetAgent(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if a.Status != "online" || a.Version != "1.2.3" || !a.LastSeenAt.Equal(now) {
		t.Fatalf("unexpected agent %+v", a)
	}
}

func TestReportEventsBatchesLargeStreamsKeepingAccounting(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	const unique = 502
	for i := 1; i <= 500; i++ {
		if err := stream.Send(ev(fmt.Sprintf("b%04d", i), uint64(i))); err != nil {
			t.Fatal(err)
		}
	}
	// Duplicate after the first batch boundary exercises dedup against stored rows.
	if err := stream.Send(ev("b0001", 1)); err != nil {
		t.Fatal(err)
	}
	bad := ev("bad", 9000)
	bad.Category = pb.Category_CATEGORY_UNSPECIFIED
	if err := stream.Send(bad); err != nil {
		t.Fatal(err)
	}
	for i := 501; i <= unique; i++ {
		if err := stream.Send(ev(fmt.Sprintf("b%04d", i), uint64(i))); err != nil {
			t.Fatal(err)
		}
	}
	sum, err := stream.CloseAndRecv()
	if err != nil {
		t.Fatal(err)
	}
	if sum.Accepted != unique+1 || sum.Rejected != 1 {
		t.Fatalf("summary accepted=%d rejected=%d, want %d/1", sum.Accepted, sum.Rejected, unique+1)
	}
	stored, err := st.QueryByInstance(ctx, "inst1", 1000)
	if err != nil {
		t.Fatal(err)
	}
	if len(stored) != unique {
		t.Fatalf("stored %d events, want %d", len(stored), unique)
	}
}

func TestReportEventsOnlyInvalidDoesNotTouchAgent(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	bad := ev("bad", 1)
	bad.Category = pb.Category_CATEGORY_UNSPECIFIED
	if err := stream.Send(bad); err != nil {
		t.Fatal(err)
	}
	if _, err := stream.CloseAndRecv(); err != nil {
		t.Fatal(err)
	}
	if _, err := st.GetAgent(ctx, "inst1"); err == nil {
		t.Fatal("agent created although no event was accepted")
	}
}

func TestHeartbeatApplyUpdateVersion(t *testing.T) {
	ctx := context.Background()
	cases := []struct {
		name, reported, want string
		cleared              bool
	}{
		{"strictly older gets the target", "1.0.0", "1.2.0", false},
		{"equal clears", "1.2.0", "", true},
		{"newer clears", "1.3.0", "", true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			bin := filepath.Join(t.TempDir(), "agent-bin")
			if err := os.WriteFile(bin, []byte("x"), 0o600); err != nil {
				t.Fatal(err)
			}
			c, st := setupWith(t, true, ingest.WithAgentBinary(bin), ingest.WithAgentVersionRunner(func(context.Context, string) (string, error) { return "1.2.0", nil }))
			if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"}); err != nil {
				t.Fatal(err)
			}
			if err := st.SetAgentUpdateTarget(ctx, "inst1", "1.2.0"); err != nil {
				t.Fatal(err)
			}
			resp, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: tc.reported})
			if err != nil {
				t.Fatal(err)
			}
			if resp.GetApplyUpdateVersion() != tc.want {
				t.Fatalf("apply_update_version = %q, want %q", resp.GetApplyUpdateVersion(), tc.want)
			}
			a, _ := st.GetAgent(ctx, "inst1")
			if tc.cleared && a.UpdateTarget != "" || !tc.cleared && a.UpdateTarget != "1.2.0" {
				t.Fatalf("stored target = %q", a.UpdateTarget)
			}
		})
	}
	t.Run("no target stays empty", func(t *testing.T) {
		c, _ := setup(t)
		resp, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0"})
		if err != nil || resp.GetApplyUpdateVersion() != "" || resp.GetConfigChanged() {
			t.Fatalf("resp %+v err %v", resp, err)
		}
	})
}

func TestHeartbeatPersistsAuditHealth(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	i64 := func(v int64) *int64 { return &v }
	str := func(v string) *string { return &v }
	yes := true
	code := int32(33224)
	first := &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0", AuditHealth: []*pb.AuditHealth{
		{Path: "a", AuditName: "SQLAudit", Enabled: &yes, StatusDesc: str("STARTED"),
			NewestEventUnixMs: i64(now.Add(-time.Minute).UnixMilli()), LagSeconds: i64(60), DiskFreeBytes: i64(123),
			LastErrorCode: &code, LastErrorMessage: str("missing files")},
		{Path: "b"},
	}}
	if _, err := c.Heartbeat(ctx, first); err != nil {
		t.Fatal(err)
	}
	got, err := st.ListAgentAuditHealth(ctx)
	if err != nil {
		t.Fatal(err)
	}
	rows := got["inst1"]
	if len(rows) != 2 || rows[0].Path != "a" || rows[1].Path != "b" {
		t.Fatalf("rows = %+v", rows)
	}
	a := rows[0]
	if a.AuditName != "SQLAudit" || a.Enabled == nil || !*a.Enabled || *a.StatusDesc != "STARTED" || *a.LagSeconds != 60 ||
		*a.DiskFreeBytes != 123 || *a.LastErrorCode != 33224 || *a.LastErrorMessage != "missing files" ||
		a.NewestEventAt == nil || !a.NewestEventAt.Equal(now.Add(-time.Minute)) || !a.ReportedAt.Equal(now) {
		t.Fatalf("row a = %+v", a)
	}
	if rows[1].Enabled != nil || rows[1].LagSeconds != nil {
		t.Fatalf("absent optional fields must stay nil: %+v", rows[1])
	}

	// The next report replaces the rows: the path no longer reported disappears.
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0",
		AuditHealth: []*pb.AuditHealth{{Path: "b", LagSeconds: i64(5)}}}); err != nil {
		t.Fatal(err)
	}
	got, _ = st.ListAgentAuditHealth(ctx)
	if rows := got["inst1"]; len(rows) != 1 || rows[0].Path != "b" || *rows[0].LagSeconds != 5 {
		t.Fatalf("rows after replace = %+v", got["inst1"])
	}

	// A heartbeat from an older agent (no audit_health) leaves no health: unknown.
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "0.9.0"}); err != nil {
		t.Fatal(err)
	}
	got, _ = st.ListAgentAuditHealth(ctx)
	if len(got["inst1"]) != 0 {
		t.Fatalf("rows for an agent without health = %+v, want none", got["inst1"])
	}
}

func TestHeartbeatPersistsNotice(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	str := func(v string) *string { return &v }
	code := int32(33224)
	notice := "1 registro de auditoría ilegible en el archivo; se continuó leyendo el resto"
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "1.0.0", AuditHealth: []*pb.AuditHealth{
		{Path: "a", Notice: str(notice)},
		{Path: "b", LastErrorCode: &code, LastErrorMessage: str("missing files")},
		{Path: "c", Notice: str("aviso de lectura"), LastErrorMessage: str("boom")},
	}}); err != nil {
		t.Fatal(err)
	}
	got, err := st.ListAgentAuditHealth(ctx)
	if err != nil || len(got["inst1"]) != 3 {
		t.Fatalf("health = %+v, %v", got, err)
	}
	a, b, both := got["inst1"][0], got["inst1"][1], got["inst1"][2]
	if a.Notice != notice || a.LastErrorCode != nil || a.LastErrorMessage != nil {
		t.Fatalf("notice-only row = %+v, want notice separated from last_error_*", a)
	}
	if b.Notice != "" || b.LastErrorCode == nil || *b.LastErrorCode != 33224 || b.LastErrorMessage == nil || *b.LastErrorMessage != "missing files" {
		t.Fatalf("error-only row = %+v, want real error without notice", b)
	}
	if both.Notice != "aviso de lectura" || both.LastErrorMessage == nil || *both.LastErrorMessage != "boom" {
		t.Fatalf("combined row = %+v, want both notice and real error persisted", both)
	}

	// An old agent without the notice field clears it on the next report.
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AgentVersion: "0.9.0", AuditHealth: []*pb.AuditHealth{
		{Path: "a"},
	}}); err != nil {
		t.Fatal(err)
	}
	got, _ = st.ListAgentAuditHealth(ctx)
	if len(got["inst1"]) != 1 || got["inst1"][0].Notice != "" {
		t.Fatalf("legacy report after notice = %+v, want empty notice", got["inst1"])
	}
}

func TestHeartbeatPersistsReadingMode(t *testing.T) {
	ctx := context.Background()
	for _, tc := range []struct {
		name string
		mode pb.ReadingMode
		want string
	}{
		{"unspecified", pb.ReadingMode_READING_MODE_UNSPECIFIED, ""},
		{"per file", pb.ReadingMode_READING_MODE_PER_FILE, "per_file"},
		{"whole pattern", pb.ReadingMode_READING_MODE_WHOLE_PATTERN, "whole_pattern"},
		{"full scan fallback", pb.ReadingMode_READING_MODE_FULL_SCAN_FALLBACK, "full_scan_fallback"},
		{"unknown enum", pb.ReadingMode(99), ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			c, st := setup(t)
			if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditHealth: []*pb.AuditHealth{{
				Path: "p", ReadingMode: tc.mode,
			}}}); err != nil {
				t.Fatal(err)
			}
			got, err := st.ListAgentAuditHealth(ctx)
			if err != nil || len(got["inst1"]) != 1 {
				t.Fatalf("health = %+v, %v", got, err)
			}
			if got["inst1"][0].ReadingMode != tc.want {
				t.Fatalf("reading_mode = %q, want %q", got["inst1"][0].ReadingMode, tc.want)
			}
		})
	}
}

func TestHeartbeatBoundsUntrustedAuditHealth(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	neg := int64(-1)
	big := strings.Repeat("é", 2000) // 2 bytes per rune: 4000 bytes
	long := strings.Repeat("x", 600)
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditHealth: []*pb.AuditHealth{{
		Path: long, AuditName: big, StatusDesc: &big, LastErrorMessage: &big, Notice: &big,
		LagSeconds: &neg, DiskFreeBytes: &neg, DiskTotalBytes: &neg,
	}}}); err != nil {
		t.Fatal(err)
	}
	rows, err := st.ListAgentAuditHealth(ctx)
	if err != nil || len(rows["inst1"]) != 1 {
		t.Fatalf("rows = %+v, %v", rows, err)
	}
	r := rows["inst1"][0]
	if len(r.Path) != 512 || len(r.AuditName) != 512 || len(*r.StatusDesc) != 64 || len(*r.LastErrorMessage) != 2048 || len(r.Notice) != 512 {
		t.Fatalf("lengths path=%d name=%d status=%d msg=%d notice=%d", len(r.Path), len(r.AuditName), len(*r.StatusDesc), len(*r.LastErrorMessage), len(r.Notice))
	}
	for _, s := range []string{r.AuditName, *r.StatusDesc, *r.LastErrorMessage, r.Notice} {
		if !utf8.ValidString(s) {
			t.Fatalf("truncated string is not valid UTF-8: %q", s)
		}
	}
	if r.LagSeconds != nil || r.DiskFreeBytes != nil || r.DiskTotalBytes != nil {
		t.Fatalf("negative values must be absent: %+v", r)
	}

	many := make([]*pb.AuditHealth, 100)
	for i := range many {
		many[i] = &pb.AuditHealth{Path: fmt.Sprintf("p%03d", i)}
	}
	if _, err := c.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditHealth: many}); err != nil {
		t.Fatal(err)
	}
	rows, _ = st.ListAgentAuditHealth(ctx)
	if len(rows["inst1"]) != 64 {
		t.Fatalf("stored %d entries, want 64", len(rows["inst1"]))
	}
}

func TestFetchConfigSendsSeveralConditionsOnlyInTheNewField(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	for _, conds := range [][]store.ExclusionCondition{
		{{Field: "principal", Pattern: "svc"}, {Field: "host_name", Pattern: "WS1"}},
		{{Field: "database", Pattern: "tmp"}},
	} {
		if _, err := st.CreateExclusion(ctx, store.ExclusionRule{Scope: store.ExclusionScopeGlobal, Conditions: conds, Enabled: true}, now); err != nil {
			t.Fatal(err)
		}
	}
	cfg, err := c.FetchConfig(ctx, &pb.FetchConfigRequest{InstanceId: "inst1"})
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, r := range cfg.Exclusions {
		s := r.Field + "|" + r.Pattern
		for _, x := range r.Conditions {
			s += "|" + x.Field + "=" + x.Pattern
		}
		got = append(got, s)
	}
	if want := []string{"||principal=svc|host_name=WS1", "database|tmp"}; !slices.Equal(got, want) {
		t.Fatalf("exclusions = %q, want %q", got, want)
	}
}
