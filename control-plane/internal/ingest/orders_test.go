package ingest_test

import (
	"context"
	"encoding/json"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/grpc/test/bufconn"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

// consoleEnv is the gRPC server and the HTTP API over one store and one clock.
type consoleEnv struct {
	agent pb.AuditServiceClient
	http  http.Handler
	st    *store.Store
	now   *time.Time
}

func newConsole(t *testing.T) consoleEnv {
	t.Helper()
	clock := now
	tick := func() time.Time { return clock }
	st, err := store.Open(filepath.Join(t.TempDir(), "o.db"))
	if err != nil {
		t.Fatal(err)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	lis := bufconn.Listen(1 << 20)
	srv := grpc.NewServer()
	pb.RegisterAuditServiceServer(srv, ingest.NewServer(st, log, tick, ingest.AllowInsecure()))
	go func() { _ = srv.Serve(lis) }()
	conn, err := grpc.NewClient("passthrough:///bufnet",
		grpc.WithContextDialer(func(context.Context, string) (net.Conn, error) { return lis.Dial() }),
		grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close(); srv.Stop(); _ = st.Close() })
	return consoleEnv{agent: pb.NewAuditServiceClient(conn), st: st, now: &clock,
		http: api.NewHandler(st, log, "admintoken", api.WithClock(tick))}
}

func (e consoleEnv) call(t *testing.T, method, path, token, body string) (int, map[string]any) {
	t.Helper()
	req := httptest.NewRequest(method, path, strings.NewReader(body))
	req.Host = "localhost"
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	req.Header.Set("Content-Type", "application/json")
	rec := httptest.NewRecorder()
	e.http.ServeHTTP(rec, req)
	out := map[string]any{}
	_ = json.Unmarshal(rec.Body.Bytes(), &out)
	return rec.Code, out
}

func (e consoleEnv) order(t *testing.T, id, action string) (int, map[string]any) {
	t.Helper()
	return e.call(t, "POST", "/api/agents/"+id+"/orders", "admintoken", `{"action":"`+action+`"}`)
}

func (e consoleEnv) beat(t *testing.T, req *pb.HeartbeatRequest) *pb.HeartbeatResponse {
	t.Helper()
	resp, err := e.agent.Heartbeat(context.Background(), req)
	if err != nil {
		t.Fatal(err)
	}
	return resp
}

func (e consoleEnv) latestOrder(t *testing.T, id string) map[string]any {
	t.Helper()
	code, body := e.call(t, "GET", "/api/agents/"+id+"/orders", "admintoken", "")
	orders, _ := body["orders"].([]any)
	if code != 200 || len(orders) == 0 {
		t.Fatalf("GET orders = %d %v", code, body)
	}
	return orders[0].(map[string]any)
}

func serviceBeat(id string) *pb.HeartbeatRequest {
	return &pb.HeartbeatRequest{InstanceId: id, AgentVersion: "1.0.0", Os: "windows",
		StartedUnixMs:    now.Add(-time.Hour).UnixMilli(),
		SupportedActions: []pb.AgentAction{pb.AgentAction_AGENT_ACTION_RESTART, pb.AgentAction_AGENT_ACTION_READ_INVENTORY}}
}

func TestRestartOrderIsDeliveredOnceAndConfirmed(t *testing.T) {
	e := newConsole(t)
	e.beat(t, serviceBeat("sql-01"))
	e.beat(t, serviceBeat("sql-02"))

	code, body := e.order(t, "sql-01", "restart")
	if code != http.StatusAccepted || body["state"] != "requested" || body["requested_by"] == "" ||
		body["requested_at"] == nil || body["expires_at"] != "2026-05-01T12:10:00Z" {
		t.Fatalf("create = %d %v", code, body)
	}
	if code, body = e.order(t, "sql-01", "read_inventory"); code != 409 || body["code"] != "order_pending" {
		t.Fatalf("second order = %d %v", code, body)
	}
	if o := e.beat(t, serviceBeat("sql-02")).GetOrder(); o != nil {
		t.Fatalf("another agent got %v", o)
	}
	order := e.beat(t, serviceBeat("sql-01")).GetOrder()
	if order.GetId() == "" || order.GetAction() != pb.AgentAction_AGENT_ACTION_RESTART {
		t.Fatalf("delivered %v", order)
	}

	ack := serviceBeat("sql-01")
	ack.OrderReport = &pb.AgentOrderReport{Id: order.GetId(), State: pb.AgentOrderState_AGENT_ORDER_STATE_RECEIVED}
	if o := e.beat(t, ack).GetOrder(); o != nil {
		t.Fatalf("redelivered %v", o)
	}
	if got := e.latestOrder(t, "sql-01"); got["state"] != "received" || got["received_at"] == nil {
		t.Fatalf("after ack: %v", got)
	}

	done := serviceBeat("sql-01")
	done.StartedUnixMs = now.Add(time.Minute).UnixMilli()
	done.OrderReport = &pb.AgentOrderReport{Id: order.GetId(), State: pb.AgentOrderState_AGENT_ORDER_STATE_DONE}
	*e.now = now.Add(time.Minute)
	e.beat(t, done)
	got := e.latestOrder(t, "sql-01")
	if got["state"] != "done" || got["agent_started_at"] != "2026-05-01T12:01:00Z" || got["completed_at"] == nil {
		t.Fatalf("after restart: %v", got)
	}
	// Restarts are limited; other actions are not.
	if code, body = e.order(t, "sql-01", "restart"); code != 429 || body["code"] != "restart_too_soon" {
		t.Fatalf("restart right after = %d %v", code, body)
	}
	if code, body = e.order(t, "sql-01", "read_inventory"); code != 202 {
		t.Fatalf("read_inventory after restart = %d %v", code, body)
	}
	*e.now = now.Add(6 * time.Minute)
	e.beat(t, serviceBeat("sql-01"))
	if code, body = e.order(t, "sql-01", "read_inventory"); code != 409 || body["code"] != "order_pending" {
		t.Fatalf("pending inventory = %d %v", code, body)
	}
}

func TestOrderExpiresAndIsNeverDeliveredLate(t *testing.T) {
	e := newConsole(t)
	e.beat(t, serviceBeat("sql-01"))
	if code, body := e.order(t, "sql-01", "restart"); code != 202 {
		t.Fatalf("create = %d %v", code, body)
	}
	*e.now = now.Add(10 * time.Minute)
	if o := e.beat(t, serviceBeat("sql-01")).GetOrder(); o != nil {
		t.Fatalf("expired order delivered: %v", o)
	}
	if got := e.latestOrder(t, "sql-01"); got["state"] != "expired" || got["received_at"] != nil {
		t.Fatalf("order = %v", got)
	}
}

func TestOrderRejections(t *testing.T) {
	e := newConsole(t)
	old := &pb.HeartbeatRequest{InstanceId: "old", AgentVersion: "0.1.0"}
	fg := serviceBeat("fg")
	fg.Os = "linux"
	fg.SupportedActions = []pb.AgentAction{pb.AgentAction_AGENT_ACTION_READ_INVENTORY}
	e.beat(t, old)
	e.beat(t, fg)
	e.beat(t, serviceBeat("sql-01"))
	viewer := "viewer-token"
	if err := e.st.CreateSession(context.Background(), store.Session{TokenHash: auth.HashToken(viewer), Username: "v",
		Role: auth.RoleViewer, CreatedAt: now, ExpiresAt: now.Add(time.Hour), LastSeenAt: now}); err != nil {
		t.Fatal(err)
	}

	for _, c := range []struct {
		name, method, path, token, body string
		status                          int
		code                            string
	}{
		{"viewer", "POST", "/api/agents/sql-01/orders", viewer, `{"action":"restart"}`, 403, ""},
		{"anonymous", "POST", "/api/agents/sql-01/orders", "", `{"action":"restart"}`, 401, ""},
		{"anonymous read", "GET", "/api/agents/sql-01/orders", "", "", 401, ""},
		{"free command", "POST", "/api/agents/sql-01/orders", "admintoken", `{"action":"shutdown"}`, 400, "invalid_action"},
		{"unknown agent", "POST", "/api/agents/nope/orders", "admintoken", `{"action":"restart"}`, 404, ""},
		{"old agent", "POST", "/api/agents/old/orders", "admintoken", `{"action":"restart"}`, 409, "agent_unsupported"},
		{"foreground agent", "POST", "/api/agents/fg/orders", "admintoken", `{"action":"restart"}`, 409, "restart_not_supported"},
	} {
		code, body := e.call(t, c.method, c.path, c.token, c.body)
		if code != c.status || (c.code != "" && body["code"] != c.code) {
			t.Errorf("%s = %d %v, want %d %q", c.name, code, body, c.status, c.code)
		}
	}
	for _, id := range []string{"sql-01", "old", "fg"} {
		code, body := e.call(t, "GET", "/api/agents/"+id+"/orders", viewer, "")
		if orders, ok := body["orders"].([]any); code != 200 || !ok || len(orders) != 0 {
			t.Errorf("viewer read %s = %d %v, want no orders", id, code, body)
		}
	}
	_, body := e.call(t, "GET", "/api/agents/fg/orders", "admintoken", "")
	raw, _ := json.Marshal(body)
	for _, want := range []string{`"restart":{"available":false,"code":"restart_not_supported"`,
		`"read_inventory":{"available":true`, `"manual_commands":[{"command":"sudo systemctl restart sqlaudit-agent-fg","os":"linux"}]`} {
		if !strings.Contains(string(raw), want) {
			t.Errorf("state lacks %s: %s", want, raw)
		}
	}

	// Offline: the error carries the command to run on the server, per OS when
	// the agent never said which one it runs on.
	*e.now = now.Add(time.Hour)
	code, body := e.order(t, "old", "restart")
	raw, _ = json.Marshal(body["manual_commands"])
	if code != 409 || body["code"] != "agent_offline" ||
		!strings.Contains(string(raw), `Restart-Service -Name 'SqlAuditAgent$old'`) ||
		!strings.Contains(string(raw), "sudo systemctl restart sqlaudit-agent-old") {
		t.Errorf("offline = %d %v", code, body)
	}
}

func TestReportDatabasesListsEveryDatabase(t *testing.T) {
	e := newConsole(t)
	ctx := context.Background()
	tables := []store.InventoryTable{{SchemaName: "dbo", TableName: "t"}}
	for _, db := range []string{"sales", "locked", "gone"} {
		if err := e.st.ReplaceInventory(ctx, "sql-01", db, tables, now); err != nil {
			t.Fatal(err)
		}
	}
	list := func() string {
		code, body := e.call(t, "GET", "/api/inventories/databases", "admintoken", "")
		if code != 200 {
			t.Fatalf("list = %d %v", code, body)
		}
		var out []string
		for _, i := range body["items"].([]any) {
			m := i.(map[string]any)
			b, _ := json.Marshal([]any{m["database_name"], m["status"], m["tables"]})
			out = append(out, string(b))
		}
		return strings.Join(out, " ")
	}
	if got, want := list(), `["gone","unknown",1] ["locked","unknown",1] ["sales","unknown",1]`; got != want {
		t.Fatalf("before any report: %s", got)
	}
	report := func(req *pb.ReportDatabasesRequest) error {
		_, err := e.agent.ReportDatabases(ctx, req)
		return err
	}
	db := func(name string, s pb.DatabaseState) *pb.DatabaseStatus {
		return &pb.DatabaseStatus{DatabaseName: name, State: s}
	}
	if err := report(&pb.ReportDatabasesRequest{InstanceId: "sql-01", Databases: []*pb.DatabaseStatus{
		db("master", pb.DatabaseState_DATABASE_STATE_SYSTEM),
		db("sales", pb.DatabaseState_DATABASE_STATE_READ),
		db("locked", pb.DatabaseState_DATABASE_STATE_NO_PERMISSION),
		db("old", pb.DatabaseState_DATABASE_STATE_OFFLINE),
		db("odd", pb.DatabaseState_DATABASE_STATE_ERROR),
	}}); err != nil {
		t.Fatal(err)
	}
	// "gone" is no longer in sys.databases: it is not listed.
	want := `["locked","no_permission",1] ["master","system",0] ["odd","error",0] ["old","offline",0] ["sales","read",1]`
	if got := list(); got != want {
		t.Fatalf("after report: %s", got)
	}
	for name, req := range map[string]*pb.ReportDatabasesRequest{
		"empty":         {InstanceId: "sql-01"},
		"no name":       {InstanceId: "sql-01", Databases: []*pb.DatabaseStatus{db("", pb.DatabaseState_DATABASE_STATE_READ)}},
		"unknown state": {InstanceId: "sql-01", Databases: []*pb.DatabaseStatus{db("x", 0)}},
	} {
		if err := report(req); status.Code(err) != codes.InvalidArgument {
			t.Errorf("%s: %v", name, err)
		}
	}
	if got := list(); got != want {
		t.Fatalf("rejected reports changed the list: %s", got)
	}
}

func TestRefusedRestartAndBlockedUpdateAreShownHonestly(t *testing.T) {
	e := newConsole(t)
	e.beat(t, serviceBeat("sql-01"))
	if code, body := e.order(t, "sql-01", "restart"); code != 202 {
		t.Fatalf("create = %d %v", code, body)
	}
	order := e.beat(t, serviceBeat("sql-01")).GetOrder()

	blocked := serviceBeat("sql-01")
	blocked.SupportedActions = []pb.AgentAction{pb.AgentAction_AGENT_ACTION_READ_INVENTORY}
	blocked.RestartBlocker = pb.RestartBlocker_RESTART_BLOCKER_RECOVERY_NOT_CONFIGURED
	blocked.OrderReport = &pb.AgentOrderReport{Id: order.GetId(), State: pb.AgentOrderState_AGENT_ORDER_STATE_REFUSED}
	e.beat(t, blocked)
	if got := e.latestOrder(t, "sql-01"); got["state"] != "not_possible" || got["completed_at"] == nil {
		t.Fatalf("refused order = %v", got)
	}
	*e.now = now.Add(6 * time.Minute)
	e.beat(t, blocked)
	code, body := e.order(t, "sql-01", "restart")
	if code != 409 || body["code"] != "restart_not_supported" || !strings.Contains(body["error"].(string), "recovery settings") {
		t.Fatalf("blocked restart = %d %v", code, body)
	}
	// A blocked agent with no other action is not an old agent.
	blocked.SupportedActions = nil
	e.beat(t, blocked)
	if _, body = e.order(t, "sql-01", "restart"); body["code"] != "restart_not_supported" {
		t.Fatalf("blocked, no actions = %v", body)
	}

	blockedUpdate := func() any {
		req := httptest.NewRequest("GET", "/api/agents", nil)
		req.Host = "localhost"
		req.Header.Set("Authorization", "Bearer admintoken")
		rec := httptest.NewRecorder()
		e.http.ServeHTTP(rec, req)
		var agents []map[string]any
		if err := json.Unmarshal(rec.Body.Bytes(), &agents); err != nil || len(agents) != 1 {
			t.Fatalf("agents = %d %s", rec.Code, rec.Body)
		}
		return agents[0]["update_blocked"]
	}
	if got := blockedUpdate(); got != nil {
		t.Fatalf("without a target: %v", got)
	}
	if err := e.st.SetAgentUpdateTarget(context.Background(), "sql-01", "9.0.0"); err != nil {
		t.Fatal(err)
	}
	if got := blockedUpdate(); got != "recovery_not_configured" {
		t.Fatalf("with a target: %v", got)
	}
}

func TestRestartBlockerIsStructuredInAvailabilityAndRefusal(t *testing.T) {
	for _, tc := range []struct {
		name    string
		blocker pb.RestartBlocker
		want    string
		message string
	}{
		{"not a service", pb.RestartBlocker_RESTART_BLOCKER_NOT_A_SERVICE, "not_a_service",
			"the agent does not run as a service: restart it on its server"},
		{"recovery not configured", pb.RestartBlocker_RESTART_BLOCKER_RECOVERY_NOT_CONFIGURED, "recovery_not_configured",
			"the service manager would not start the agent again (recovery settings missing or incomplete): fix them or restart it on its server"},
		{"recovery unverified", pb.RestartBlocker_RESTART_BLOCKER_RECOVERY_UNVERIFIED, "recovery_unverified",
			"the agent could not verify that its service manager would start it again: restart it on its server"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			e := newConsole(t)
			req := serviceBeat("sql-01")
			req.SupportedActions = []pb.AgentAction{pb.AgentAction_AGENT_ACTION_READ_INVENTORY}
			req.RestartBlocker = tc.blocker
			e.beat(t, req)

			_, state := e.call(t, "GET", "/api/agents/sql-01/orders", "admintoken", "")
			actions := state["actions"].(map[string]any)
			restart := actions["restart"].(map[string]any)
			if restart["available"] != false || restart["code"] != "restart_not_supported" ||
				restart["message"] != tc.message || restart["restart_blocker"] != tc.want {
				t.Fatalf("restart availability = %v, want blocker %q", restart, tc.want)
			}
			inv := actions["read_inventory"].(map[string]any)
			if inv["available"] != true {
				t.Fatalf("read_inventory availability = %v", inv)
			}
			if _, ok := inv["restart_blocker"]; ok {
				t.Fatalf("read_inventory carries restart_blocker: %v", inv)
			}

			code, body := e.order(t, "sql-01", "restart")
			if code != 409 || body["code"] != "restart_not_supported" || body["error"] != tc.message ||
				body["restart_blocker"] != tc.want {
				t.Fatalf("restart refusal = %d %v, want blocker %q", code, body, tc.want)
			}
			if _, ok := body["manual_commands"]; !ok {
				t.Fatalf("refusal lost manual_commands: %v", body)
			}
		})
	}

	t.Run("not blocked has no field", func(t *testing.T) {
		e := newConsole(t)
		e.beat(t, serviceBeat("sql-01"))
		_, state := e.call(t, "GET", "/api/agents/sql-01/orders", "admintoken", "")
		restart := state["actions"].(map[string]any)["restart"].(map[string]any)
		if restart["available"] != true {
			t.Fatalf("restart availability = %v", restart)
		}
		if _, ok := restart["restart_blocker"]; ok {
			t.Fatalf("available restart carries restart_blocker: %v", restart)
		}
	})
}

func TestRestartReplacesAPendingInventoryRead(t *testing.T) {
	for _, received := range []bool{false, true} {
		e := newConsole(t)
		e.beat(t, serviceBeat("sql-01"))
		if code, body := e.order(t, "sql-01", "read_inventory"); code != 202 {
			t.Fatalf("read = %d %v", code, body)
		}
		if received {
			read := e.beat(t, serviceBeat("sql-01")).GetOrder()
			ack := serviceBeat("sql-01")
			ack.OrderReport = &pb.AgentOrderReport{Id: read.GetId(), State: pb.AgentOrderState_AGENT_ORDER_STATE_RECEIVED}
			e.beat(t, ack)
		}
		_, state := e.call(t, "GET", "/api/agents/sql-01/orders", "admintoken", "")
		if a := state["actions"].(map[string]any)["restart"].(map[string]any); a["available"] != true {
			t.Fatalf("received=%v: restart unavailable: %v", received, a)
		}
		*e.now = now.Add(time.Minute)
		if code, body := e.order(t, "sql-01", "restart"); code != 202 {
			t.Fatalf("received=%v: restart = %d %v", received, code, body)
		}
		if o := e.beat(t, serviceBeat("sql-01")).GetOrder(); o.GetAction() != pb.AgentAction_AGENT_ACTION_RESTART {
			t.Fatalf("received=%v: delivered %v", received, o)
		}
		_, state = e.call(t, "GET", "/api/agents/sql-01/orders", "admintoken", "")
		orders := state["orders"].([]any)
		if old := orders[1].(map[string]any); old["action"] != "read_inventory" || old["state"] != "cancelled" {
			t.Fatalf("received=%v: replaced order = %v", received, old)
		}
		if code, body := e.order(t, "sql-01", "read_inventory"); code != 409 || body["code"] != "order_pending" {
			t.Fatalf("received=%v: read over a restart = %d %v", received, code, body)
		}
	}
}
