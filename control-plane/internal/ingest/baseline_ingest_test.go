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
)

func baselineItem(key, value string) *pb.BaselineItem {
	return &pb.BaselineItem{Key: key, Value: value}
}

func baselineBatch(instance, section, database string, complete bool, items ...*pb.BaselineItem) *pb.BaselineBatch {
	return &pb.BaselineBatch{InstanceId: instance, Section: section, DatabaseName: database, Items: items, Complete: complete}
}

func sendBaseline(stream pb.AuditService_ReportBaselineClient, batches []*pb.BaselineBatch) error {
	for _, batch := range batches {
		if err := stream.Send(batch); errors.Is(err, io.EOF) {
			return nil
		} else if err != nil {
			return err
		}
	}
	return nil
}

func reportBaseline(ctx context.Context, c pb.AuditServiceClient, batches ...*pb.BaselineBatch) (*pb.BaselineSummary, error) {
	stream, err := c.ReportBaseline(ctx)
	if err != nil {
		return nil, err
	}
	if err := sendBaseline(stream, batches); err != nil {
		return nil, err
	}
	return stream.CloseAndRecv()
}

func TestMTLSReportBaselineRejectsInvalidAndIncompleteStreams(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	c := inventoryMTLSClient(t, env, "inst1")

	if _, err := reportBaseline(ctx, c,
		baselineBatch("inst1", "server_config", "", true,
			baselineItem("xp_cmdshell", `{"value":0,"value_in_use":0,"is_dynamic":true,"is_advanced":true}`)),
	); err != nil {
		t.Fatalf("valid baseline: %v", err)
	}

	for _, tc := range []struct {
		name    string
		batches []*pb.BaselineBatch
		want    codes.Code
	}{
		{"incomplete stream", []*pb.BaselineBatch{
			baselineBatch("inst1", "server_config", "", false, baselineItem("a", `{"value":1}`)),
		}, codes.InvalidArgument},
		{"unknown section", []*pb.BaselineBatch{
			baselineBatch("inst1", "nope", "", true, baselineItem("a", `{"value":1}`)),
		}, codes.InvalidArgument},
		{"db section without database", []*pb.BaselineBatch{
			baselineBatch("inst1", "db_roles", "", true, baselineItem(`["r","m"]`, `{"role":"r","member":"m"}`)),
		}, codes.InvalidArgument},
		{"batch after complete", []*pb.BaselineBatch{
			baselineBatch("inst1", "server_config", "", true),
			baselineBatch("inst1", "server_config", "", true),
		}, codes.InvalidArgument},
		{"claim mismatch", []*pb.BaselineBatch{
			baselineBatch("victim", "server_config", "", true),
		}, codes.PermissionDenied},
		{"empty instance", []*pb.BaselineBatch{
			baselineBatch("", "server_config", "", true),
		}, codes.InvalidArgument},
		{"key too long", []*pb.BaselineBatch{
			baselineBatch("inst1", "server_config", "", true, baselineItem(strings.Repeat("k", 257), `{}`)),
		}, codes.ResourceExhausted},
		{"value too long", []*pb.BaselineBatch{
			baselineBatch("inst1", "server_config", "", true, baselineItem("k", strings.Repeat("v", 1001))),
		}, codes.ResourceExhausted},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := reportBaseline(ctx, c, tc.batches...); status.Code(err) != tc.want {
				t.Fatalf("error = %v, want %s", err, tc.want)
			}
		})
	}
}

func TestMTLSReportBaselineSkipsMalformedItems(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	c := inventoryMTLSClient(t, env, "inst1")
	sum, err := reportBaseline(ctx, c,
		baselineBatch("inst1", "server_config", "", false,
			baselineItem("good", `{"value":1,"is_advanced":false}`),
			baselineItem("bad", `not json`),
			baselineItem("", `{}`),
		),
		baselineBatch("inst1", "server_config", "", true),
	)
	if err != nil {
		t.Fatal(err)
	}
	if sum.Items != 1 {
		t.Fatalf("items = %d, want 1 (malformed skipped)", sum.Items)
	}
}

func TestMTLSReportBaselineReplacesAndDiffsLeavingPreviousOnError(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	env := startMTLS(t)
	seedInstance(t, env, "inst1")
	c := inventoryMTLSClient(t, env, "inst1")

	if _, err := reportBaseline(ctx, c, baselineBatch("inst1", "server_config", "", true,
		baselineItem("xp_cmdshell", `{"value":0,"is_advanced":true}`),
		baselineItem("remote access", `{"value":1,"is_advanced":true}`),
	)); err != nil {
		t.Fatal(err)
	}
	items, err := env.st.BaselineItems(ctx, "inst1", "", "")
	if err != nil || len(items) != 2 {
		t.Fatalf("items = %+v, err %v", items, err)
	}
	changes, err := env.st.BaselineChanges(ctx, "inst1", time.Time{}, time.Time{})
	if err != nil || len(changes) != 0 {
		t.Fatalf("first snapshot changes = %+v, err %v", changes, err)
	}
	before := items

	// Incomplete stream leaves the previous snapshot and its history untouched.
	if _, err := reportBaseline(ctx, c, baselineBatch("inst1", "server_config", "", false,
		baselineItem("xp_cmdshell", `{"value":9,"is_advanced":true}`),
	)); status.Code(err) != codes.InvalidArgument {
		t.Fatalf("incomplete = %v, want InvalidArgument", err)
	}
	got, _ := env.st.BaselineItems(ctx, "inst1", "", "")
	if len(got) != len(before) {
		t.Fatalf("incomplete changed snapshot: %+v", got)
	}
	changes, _ = env.st.BaselineChanges(ctx, "inst1", time.Time{}, time.Time{})
	if len(changes) != 0 {
		t.Fatalf("incomplete recorded changes: %+v", changes)
	}

	// A second complete snapshot records added, changed and removed items.
	if _, err := reportBaseline(ctx, c, baselineBatch("inst1", "server_config", "", true,
		baselineItem("xp_cmdshell", `{"value":1,"is_advanced":true}`),
		baselineItem("max server memory (MB)", `{"value":100,"is_advanced":true}`),
	)); err != nil {
		t.Fatal(err)
	}
	changes, err = env.st.BaselineChanges(ctx, "inst1", time.Time{}, time.Time{})
	if err != nil || len(changes) != 3 {
		t.Fatalf("second snapshot changes = %+v, err %v", changes, err)
	}
	var added, changed, removed int
	for _, ch := range changes {
		switch {
		case ch.Before == nil:
			added++
		case ch.After == nil:
			removed++
		default:
			changed++
		}
	}
	if added != 1 || changed != 1 || removed != 1 {
		t.Fatalf("diff counts added/changed/removed = %d/%d/%d\n%+v", added, changed, removed, changes)
	}
}
