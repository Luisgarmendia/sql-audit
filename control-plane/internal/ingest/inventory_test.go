package ingest_test

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"net"
	"path/filepath"
	"reflect"
	"testing"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

func inventoryCol(name string, ordinal int32) *pb.InventoryColumn {
	return &pb.InventoryColumn{Name: name, Ordinal: ordinal, DataType: "int"}
}

func inventoryTable(schema, table string, cols ...*pb.InventoryColumn) *pb.InventoryTable {
	return &pb.InventoryTable{SchemaName: schema, TableName: table, Columns: cols}
}

func inventoryBatch(instance, database string, complete bool, tables ...*pb.InventoryTable) *pb.InventoryBatch {
	return &pb.InventoryBatch{InstanceId: instance, DatabaseName: database, Tables: tables, Complete: complete}
}

// startMTLSWithLimits runs the localhost mTLS test server with small inventory
// snapshot caps so boundary tests stay lightweight.
func startMTLSWithLimits(t *testing.T, maxTables, maxColumns int) mtlsEnv {
	t.Helper()
	authority, dir := newCA(t)
	st, err := store.Open(filepath.Join(t.TempDir(), "m.db"))
	if err != nil {
		t.Fatal(err)
	}
	if err := authority.EnsureServerCert(context.Background(), st, dir, []string{"localhost", "127.0.0.1"}); err != nil {
		t.Fatal(err)
	}
	creds, err := ingest.ServerTLS(filepath.Join(dir, "server.crt"), filepath.Join(dir, "server.key"), filepath.Join(dir, "ca.crt"))
	if err != nil {
		t.Fatal(err)
	}
	logs := &lockedBuf{}
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	srv := grpc.NewServer(grpc.Creds(creds))
	pb.RegisterAuditServiceServer(srv, ingest.NewServer(st, slog.New(slog.NewTextHandler(logs, nil)), func() time.Time { return now }, ingest.WithInventoryLimits(maxTables, maxColumns)))
	go func() { _ = srv.Serve(lis) }()
	t.Cleanup(func() { srv.Stop(); _ = st.Close() })
	return mtlsEnv{addr: lis.Addr().String(), ca: authority, st: st, logs: logs}
}

func inventoryMTLSClient(t *testing.T, env mtlsEnv, id string) pb.AuditServiceClient {
	t.Helper()
	certPEM, keyPEM, err := env.ca.IssueClientCert(context.Background(), env.st, id)
	if err != nil {
		t.Fatal(err)
	}
	return env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
}

// sendInventory sends batches. Send returns io.EOF once the server has ended the
// stream; the status that ended it is only returned by CloseAndRecv, so EOF
// stops the sending without being an error.
func sendInventory(stream pb.AuditService_ReportInventoryClient, batches []*pb.InventoryBatch) error {
	for _, batch := range batches {
		if err := stream.Send(batch); errors.Is(err, io.EOF) {
			return nil
		} else if err != nil {
			return err
		}
	}
	return nil
}

func reportInventory(ctx context.Context, c pb.AuditServiceClient, batches ...*pb.InventoryBatch) (*pb.ReportInventorySummary, error) {
	stream, err := c.ReportInventory(ctx)
	if err != nil {
		return nil, err
	}
	if err := sendInventory(stream, batches); err != nil {
		return nil, err
	}
	return stream.CloseAndRecv()
}

func seedInventory(t *testing.T, st *store.Store, instance, database string) {
	t.Helper()
	err := st.ReplaceInventory(context.Background(), instance, database, []store.InventoryTable{
		{SchemaName: "dbo", TableName: "old", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}},
	}, now)
	if err != nil {
		t.Fatal(err)
	}
}

func inventoryTables(t *testing.T, st *store.Store, instance, database string) []store.InventoryTable {
	t.Helper()
	got, err := st.InventoryTables(context.Background(), instance, database)
	if err != nil {
		t.Fatal(err)
	}
	return got
}

func TestMTLSReportInventoryReplacesSnapshots(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	c := inventoryMTLSClient(t, env, "inst1")

	classified := &pb.InventoryColumn{
		Name: "total", Ordinal: 2, DataType: "money", Nullable: true, IsComputed: true,
		SensitivityLabel: "Confidential", SensitivityInformationType: "Financial", SensitivityRank: "5",
	}
	sum, err := reportInventory(ctx, c,
		inventoryBatch("inst1", "orders", false,
			inventoryTable("dbo", "orders", inventoryCol("id", 1), classified)),
		inventoryBatch("inst1", "orders", true,
			inventoryTable("sales", "items", inventoryCol("sku", 1))),
	)
	if err != nil {
		t.Fatal(err)
	}
	if sum.Tables != 2 || sum.Columns != 3 {
		t.Fatalf("summary = %d/%d, want 2/3", sum.Tables, sum.Columns)
	}
	if tables, columns, err := env.st.InventoryCounts(ctx, "inst1", "orders"); err != nil || tables != 2 || columns != 3 {
		t.Fatalf("stored counts = %d/%d err %v, want 2/3", tables, columns, err)
	}
	want := []store.InventoryTable{
		{SchemaName: "dbo", TableName: "orders", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
			{
				Name: "total", Ordinal: 2, DataType: "money", Nullable: true, IsComputed: true,
				SensitivityLabel: "Confidential", SensitivityInformationType: "Financial", SensitivityRank: "5",
			},
		}},
		{SchemaName: "sales", TableName: "items", Columns: []store.InventoryColumn{
			{Name: "sku", Ordinal: 1, DataType: "int"},
		}},
	}
	if got := inventoryTables(t, env.st, "inst1", "orders"); !reflect.DeepEqual(got, want) {
		t.Fatalf("stored tables = %+v, want %+v", got, want)
	}

	// A snapshot of another database is independent.
	if _, err := reportInventory(ctx, c,
		inventoryBatch("inst1", "sales", true,
			inventoryTable("dbo", "sale_orders", inventoryCol("id", 1))),
	); err != nil {
		t.Fatal(err)
	}
	salesBefore := inventoryTables(t, env.st, "inst1", "sales")

	// The next orders snapshot replaces the previous tables.
	sum, err = reportInventory(ctx, c,
		inventoryBatch("inst1", "orders", true,
			inventoryTable("dbo", "customers", inventoryCol("email", 1))),
	)
	if err != nil {
		t.Fatal(err)
	}
	if sum.Tables != 1 || sum.Columns != 1 {
		t.Fatalf("second summary = %d/%d, want 1/1", sum.Tables, sum.Columns)
	}
	if tables, columns, err := env.st.InventoryCounts(ctx, "inst1", "orders"); err != nil || tables != 1 || columns != 1 {
		t.Fatalf("replaced counts = %d/%d err %v, want 1/1", tables, columns, err)
	}
	wantReplaced := []store.InventoryTable{
		{SchemaName: "dbo", TableName: "customers", Columns: []store.InventoryColumn{
			{Name: "email", Ordinal: 1, DataType: "int"},
		}},
	}
	if got := inventoryTables(t, env.st, "inst1", "orders"); !reflect.DeepEqual(got, wantReplaced) {
		t.Fatalf("replaced tables = %+v, want %+v", got, wantReplaced)
	}
	if got := inventoryTables(t, env.st, "inst1", "sales"); !reflect.DeepEqual(got, salesBefore) {
		t.Fatalf("other database snapshot changed: %+v, want %+v", got, salesBefore)
	}
}

func TestMTLSReportInventoryCapsEnforceLimitsAndPreserveSnapshot(t *testing.T) {
	const maxTables, maxColumns = 3, 4
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()

	tests := []struct {
		name        string
		atCap       []*pb.InventoryBatch
		overCap     []*pb.InventoryBatch
		wantTables  uint64
		wantColumns uint64
	}{
		{
			name: "tables",
			atCap: []*pb.InventoryBatch{
				inventoryBatch("inst1", "orders", false,
					inventoryTable("dbo", "t1", inventoryCol("id", 1))),
				inventoryBatch("inst1", "orders", true,
					inventoryTable("dbo", "t2", inventoryCol("id", 1)),
					inventoryTable("dbo", "t3", inventoryCol("id", 1))),
			},
			overCap: []*pb.InventoryBatch{
				inventoryBatch("inst1", "orders", false,
					inventoryTable("dbo", "t1", inventoryCol("id", 1)),
					inventoryTable("dbo", "t2", inventoryCol("id", 1))),
				inventoryBatch("inst1", "orders", true,
					inventoryTable("dbo", "t3", inventoryCol("id", 1)),
					inventoryTable("dbo", "t4", inventoryCol("id", 1))),
			},
			wantTables: 3, wantColumns: 3,
		},
		{
			name: "columns",
			atCap: []*pb.InventoryBatch{
				inventoryBatch("inst1", "orders", false,
					inventoryTable("dbo", "t1", inventoryCol("c1", 1), inventoryCol("c2", 2))),
				inventoryBatch("inst1", "orders", true,
					inventoryTable("dbo", "t2", inventoryCol("c1", 1), inventoryCol("c2", 2))),
			},
			overCap: []*pb.InventoryBatch{
				inventoryBatch("inst1", "orders", true,
					inventoryTable("dbo", "t1",
						inventoryCol("c1", 1), inventoryCol("c2", 2),
						inventoryCol("c3", 3), inventoryCol("c4", 4), inventoryCol("c5", 5))),
			},
			wantTables: 2, wantColumns: 4,
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			env := startMTLSWithLimits(t, maxTables, maxColumns)
			seedInstance(t, env, "inst1")
			c := inventoryMTLSClient(t, env, "inst1")

			sum, err := reportInventory(ctx, c, tt.atCap...)
			if err != nil {
				t.Fatalf("snapshot at cap rejected: %v", err)
			}
			if sum.Tables != tt.wantTables || sum.Columns != tt.wantColumns {
				t.Fatalf("at-cap summary = %d/%d, want %d/%d", sum.Tables, sum.Columns, tt.wantTables, tt.wantColumns)
			}
			tables, columns, err := env.st.InventoryCounts(ctx, "inst1", "orders")
			if err != nil || tables != int(tt.wantTables) || columns != int(tt.wantColumns) {
				t.Fatalf("at-cap stored counts = %d/%d err %v, want %d/%d", tables, columns, err, tt.wantTables, tt.wantColumns)
			}
			stored := inventoryTables(t, env.st, "inst1", "orders")

			if _, err := reportInventory(ctx, c, tt.overCap...); status.Code(err) != codes.ResourceExhausted {
				t.Fatalf("snapshot over cap error = %v, want ResourceExhausted", err)
			}
			if got := inventoryTables(t, env.st, "inst1", "orders"); !reflect.DeepEqual(got, stored) {
				t.Fatalf("rejected overflow changed snapshot: %+v, want %+v", got, stored)
			}
		})
	}
}

func TestMTLSReportInventoryErrorsLeaveSnapshotUntouched(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	c := inventoryMTLSClient(t, env, "inst1")
	seedInventory(t, env.st, "inst1", "orders")
	old := inventoryTables(t, env.st, "inst1", "orders")

	if sum, err := reportInventory(ctx, c,
		inventoryBatch("inst1", "orders", true,
			inventoryTable("dbo", "survivor", inventoryCol("id", 1))),
	); err != nil || sum.Tables != 1 {
		t.Fatalf("successful snapshot failed: sum=%v err=%v", sum, err)
	}
	seedInventory(t, env.st, "inst1", "orders")
	old = inventoryTables(t, env.st, "inst1", "orders")

	tests := []struct {
		name    string
		batches []*pb.InventoryBatch
	}{
		{
			name: "incomplete stream",
			batches: []*pb.InventoryBatch{
				inventoryBatch("inst1", "orders", false,
					inventoryTable("dbo", "new", inventoryCol("id", 1))),
			},
		},
		{
			name: "database changes mid-stream",
			batches: []*pb.InventoryBatch{
				inventoryBatch("inst1", "orders", false,
					inventoryTable("dbo", "new", inventoryCol("id", 1))),
				inventoryBatch("inst1", "sales", true,
					inventoryTable("dbo", "new", inventoryCol("id", 1))),
			},
		},
		{
			name: "batch after complete",
			batches: []*pb.InventoryBatch{
				inventoryBatch("inst1", "orders", true,
					inventoryTable("dbo", "new", inventoryCol("id", 1))),
				inventoryBatch("inst1", "orders", true,
					inventoryTable("dbo", "new2", inventoryCol("id", 1))),
			},
		},
		{
			name: "empty stream",
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			stream, err := c.ReportInventory(ctx)
			if err != nil {
				t.Fatal(err)
			}
			if err := sendInventory(stream, tt.batches); err != nil {
				t.Fatal(err)
			}
			_, err = stream.CloseAndRecv()
			if status.Code(err) != codes.InvalidArgument {
				t.Fatalf("error = %v, want InvalidArgument", err)
			}
			if got := inventoryTables(t, env.st, "inst1", "orders"); !reflect.DeepEqual(got, old) {
				t.Fatalf("previous snapshot changed: %+v, want %+v", got, old)
			}
			if got := inventoryTables(t, env.st, "inst1", "sales"); len(got) != 0 {
				t.Fatalf("partial sales snapshot stored: %+v", got)
			}
		})
	}
}

func TestMTLSReportInventoryRejectsIdentityMismatchAndEmptyInstance(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	seedInventory(t, env.st, "inst1", "orders")
	old := inventoryTables(t, env.st, "inst1", "orders")
	c := inventoryMTLSClient(t, env, "inst1")

	if _, err := reportInventory(ctx, c,
		inventoryBatch("victim", "orders", true,
			inventoryTable("dbo", "spoof", inventoryCol("id", 1))),
	); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("claim mismatch on first batch: %v, want PermissionDenied", err)
	}
	if got := inventoryTables(t, env.st, "victim", "orders"); len(got) != 0 {
		t.Fatalf("spoofed snapshot stored: %+v", got)
	}

	if _, err := reportInventory(ctx, c,
		inventoryBatch("", "orders", true,
			inventoryTable("dbo", "spoof", inventoryCol("id", 1))),
	); status.Code(err) != codes.InvalidArgument {
		t.Fatalf("empty instance: %v, want InvalidArgument", err)
	}

	// The claim is checked on every batch, not only the first.
	stream, err := c.ReportInventory(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := stream.Send(inventoryBatch("inst1", "orders", false,
		inventoryTable("dbo", "new", inventoryCol("id", 1)))); err != nil {
		t.Fatal(err)
	}
	_ = stream.Send(inventoryBatch("victim", "orders", true,
		inventoryTable("dbo", "new2", inventoryCol("id", 1))))
	if _, err := stream.CloseAndRecv(); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("claim mismatch on later batch: %v, want PermissionDenied", err)
	}
	if got := inventoryTables(t, env.st, "inst1", "orders"); !reflect.DeepEqual(got, old) {
		t.Fatalf("snapshot changed after mismatch: %+v, want %+v", got, old)
	}
}

// endedFirst returns client streams only once the server has answered, so a
// rejected stream is already over at the first Send: the race made certain.
type endedFirst struct{ pb.AuditServiceClient }

func (c endedFirst) ReportInventory(ctx context.Context, opts ...grpc.CallOption) (pb.AuditService_ReportInventoryClient, error) {
	stream, err := c.AuditServiceClient.ReportInventory(ctx, opts...)
	if err == nil {
		// Returns when headers or the final status arrive.
		_, _ = stream.Header()
	}
	return stream, err
}

func (c endedFirst) ReportLogs(ctx context.Context, opts ...grpc.CallOption) (pb.AuditService_ReportLogsClient, error) {
	stream, err := c.AuditServiceClient.ReportLogs(ctx, opts...)
	if err == nil {
		_, _ = stream.Header()
	}
	return stream, err
}

func TestMTLSReportInventoryRejectsRevokedCertificate(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	c := inventoryMTLSClient(t, env, "inst1")
	seedInventory(t, env.st, "inst1", "orders")
	old := inventoryTables(t, env.st, "inst1", "orders")

	if err := env.st.RevokeInstance(ctx, "inst1", "stolen", time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := reportInventory(ctx, endedFirst{c},
		inventoryBatch("inst1", "orders", true,
			inventoryTable("dbo", "new", inventoryCol("id", 1))),
	); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("revoked cert: %v, want PermissionDenied", err)
	}
	if got := inventoryTables(t, env.st, "inst1", "orders"); !reflect.DeepEqual(got, old) {
		t.Fatalf("revoked cert changed snapshot: %+v, want %+v", got, old)
	}
}

func TestMTLSReportInventoryRevocationStopsOpenStream(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	c := inventoryMTLSClient(t, env, "inst1")
	seedInventory(t, env.st, "inst1", "orders")
	old := inventoryTables(t, env.st, "inst1", "orders")

	stream, err := c.ReportInventory(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := stream.Send(inventoryBatch("inst1", "orders", false,
		inventoryTable("dbo", "new", inventoryCol("id", 1)))); err != nil {
		t.Fatal(err)
	}
	if err := env.st.RevokeInstance(ctx, "inst1", "stolen", time.Now()); err != nil {
		t.Fatal(err)
	}
	_ = stream.Send(inventoryBatch("inst1", "orders", true,
		inventoryTable("dbo", "new2", inventoryCol("id", 1))))
	if _, err := stream.CloseAndRecv(); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("open stream after revoke: %v, want PermissionDenied", err)
	}
	if got := inventoryTables(t, env.st, "inst1", "orders"); !reflect.DeepEqual(got, old) {
		t.Fatalf("revoked open stream changed snapshot: %+v, want %+v", got, old)
	}
}

func TestMTLSReportInventoryLegacyUnregisteredCertAcceptedThenRejectedAfterRevoke(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "legacy")
	certPEM, keyPEM, err := env.ca.IssueClientCert(ctx, discardRecorder{}, "legacy")
	if err != nil {
		t.Fatal(err)
	}
	c := env.dial(t, env.ca.CertPEM(), certPEM, keyPEM)
	if sum, err := reportInventory(ctx, c,
		inventoryBatch("legacy", "orders", true,
			inventoryTable("dbo", "t", inventoryCol("id", 1))),
	); err != nil || sum.Tables != 1 || sum.Columns != 1 {
		t.Fatalf("legacy cert before revoke: sum=%v err=%v", sum, err)
	}
	old := inventoryTables(t, env.st, "legacy", "orders")
	if err := env.st.RevokeInstance(ctx, "legacy", "decommissioned", time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := reportInventory(ctx, c,
		inventoryBatch("legacy", "orders", true,
			inventoryTable("dbo", "new", inventoryCol("id", 1))),
	); status.Code(err) != codes.PermissionDenied {
		t.Fatalf("legacy cert after revoke: %v, want PermissionDenied", err)
	}
	if got := inventoryTables(t, env.st, "legacy", "orders"); !reflect.DeepEqual(got, old) {
		t.Fatalf("legacy revoked cert changed snapshot: %+v, want %+v", got, old)
	}
}
