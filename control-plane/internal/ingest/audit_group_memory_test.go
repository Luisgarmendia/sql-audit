package ingest_test

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

// memoryStore counts memory writes and can make the memory fail.
type memoryStore struct {
	*store.Store
	writes              int
	failRead, failWrite bool
}

func (m *memoryStore) AuditGroupMemory(ctx context.Context, id string) (string, error) {
	if m.failRead {
		return "", errors.New("read failed")
	}
	return m.Store.AuditGroupMemory(ctx, id)
}

func (m *memoryStore) SetAuditGroupMemory(ctx context.Context, id, v string) error {
	m.writes++
	if m.failWrite {
		return errors.New("write failed")
	}
	return m.Store.SetAuditGroupMemory(ctx, id, v)
}

func (m *memoryStore) DeleteAuditGroupMemory(ctx context.Context, id string) error {
	m.writes++
	if m.failWrite {
		return errors.New("write failed")
	}
	return m.Store.DeleteAuditGroupMemory(ctx, id)
}

func TestHeartbeatRemembersThePasswordChangeGroup(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "i.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	inst := store.InstanceRecord{ID: "inst1", Name: "one", Engine: "sqlserver", Host: "h1", Port: 1433, Categories: "permission"}
	save := func() {
		t.Helper()
		if err := st.SaveInstance(ctx, inst); err != nil {
			t.Fatal(err)
		}
	}
	save()
	mem := &memoryStore{Store: st}
	srv := ingest.NewServer(mem, slog.New(slog.NewTextHandler(io.Discard, nil)), time.Now, ingest.AllowInsecure())

	// report sends one heartbeat and returns the drift reason codes. An older
	// script lacks both script-dependent groups, so withGroup toggles both.
	report := func(withGroup bool) []string {
		t.Helper()
		groups := factory.ExpectedServerGroups(inst.Categories, 0).Required
		groups = slices.DeleteFunc(slices.Clone(groups), func(g string) bool {
			return g == factory.PasswordChangeGroup || g == factory.SchemaObjectPermissionGroup
		})
		if withGroup {
			groups = append(groups, factory.PasswordChangeGroup, factory.SchemaObjectPermissionGroup)
		}
		if _, err := srv.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditSpecState: &pb.AuditSpecState{
			ServerSpecs: []*pb.ServerAuditSpec{{Name: factory.ServerSpecName, Enabled: true, ActionGroups: groups}},
			DatabaseSpecs: []*pb.DatabaseAuditSpec{{Database: "master", Name: "SqlAuditPlatform_DB", Enabled: true,
				Details: []*pb.DatabaseAuditSpecDetail{{AuditActionName: "EXECUTE", Class: "OBJECT", Schema: "sys", Object: "xp_cmdshell"}}}},
		}}); err != nil {
			t.Fatal(err)
		}
		states, err := st.ListAgentSpecState(ctx)
		if err != nil {
			t.Fatal(err)
		}
		var codes []string
		now := states["inst1"].ReportedAt
		for _, r := range health.Evaluate([]store.AuditHealth{{}}, now, now,
			&health.SpecInput{Categories: inst.Categories, State: states["inst1"]}).Reasons {
			codes = append(codes, r.Code)
		}
		return codes
	}
	check := func(step string, got []string, writes int, want ...string) {
		t.Helper()
		// Extra groups are not what this test is about, and both outdated
		// groups can report the same code.
		uniq := make([]string, 0, len(got))
		for _, c := range got {
			if c == health.CodeAuditDriftExtra || slices.Contains(uniq, c) {
				continue
			}
			uniq = append(uniq, c)
		}
		got = uniq
		if !slices.Equal(got, want) || mem.writes != writes {
			t.Fatalf("%s: codes = %v, writes = %d; want %v, %d", step, got, mem.writes, want, writes)
		}
	}
	const outdated, drift = health.CodeScriptOutdated, health.CodeAuditDrift

	check("never seen", report(false), 0, outdated)
	check("first seen", report(true), 1)
	check("seen again", report(true), 1)
	check("removed", report(false), 1, drift)
	check("still removed", report(false), 1, drift)

	inst.Categories = "login"
	save()
	check("category dropped", report(false), 2)
	check("category still dropped", report(false), 2)
	inst.Categories = "permission"
	save()
	check("category back, script not re-applied", report(false), 2, outdated)

	check("applied again", report(true), 3)
	inst.Host = "h2"
	save()
	check("pointed at another server", report(false), 3, outdated)

	mem.failWrite = true
	check("write fails, group present", report(true), 4)
	check("nothing was remembered", report(false), 4, outdated)
	mem.failWrite = false
	check("write retried", report(true), 5)
	mem.failRead = true
	check("read fails: calm note", report(false), 5, outdated)
	mem.failRead = false
	check("read works again", report(false), 5, drift)
}

func TestHeartbeatRemembersTheSchemaObjectPermissionGroup(t *testing.T) {
	ctx := context.Background()
	st, err := store.Open(filepath.Join(t.TempDir(), "schema.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	save := func(cats string) {
		t.Helper()
		if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "inst1", Name: "one", Engine: "sqlserver", Host: "h1", Port: 1433, Categories: cats}); err != nil {
			t.Fatal(err)
		}
	}
	save("permission")
	srv := ingest.NewServer(st, slog.New(slog.NewTextHandler(io.Discard, nil)), time.Now, ingest.AllowInsecure())
	report := func(password, schema bool) []string {
		t.Helper()
		groups := slices.DeleteFunc(slices.Clone(factory.ExpectedServerGroups("permission", 0).Required), func(g string) bool {
			return g == factory.PasswordChangeGroup || g == factory.SchemaObjectPermissionGroup
		})
		if password {
			groups = append(groups, factory.PasswordChangeGroup)
		}
		if schema {
			groups = append(groups, factory.SchemaObjectPermissionGroup)
		}
		if _, err := srv.Heartbeat(ctx, &pb.HeartbeatRequest{InstanceId: "inst1", AuditSpecState: &pb.AuditSpecState{
			ServerSpecs: []*pb.ServerAuditSpec{{Name: factory.ServerSpecName, Enabled: true, ActionGroups: groups}},
			DatabaseSpecs: []*pb.DatabaseAuditSpec{{Database: "master", Name: "SqlAuditPlatform_DB", Enabled: true,
				Details: []*pb.DatabaseAuditSpecDetail{{AuditActionName: "EXECUTE", Class: "OBJECT", Schema: "sys", Object: "xp_cmdshell"}}}},
		}}); err != nil {
			t.Fatal(err)
		}
		states, err := st.ListAgentSpecState(ctx)
		if err != nil {
			t.Fatal(err)
		}
		var codes []string
		now := states["inst1"].ReportedAt
		for _, r := range health.Evaluate([]store.AuditHealth{{}}, now, now,
			&health.SpecInput{Categories: "permission", State: states["inst1"]}).Reasons {
			if r.Code == health.CodeAuditDriftExtra {
				continue
			}
			codes = append(codes, r.Code)
		}
		return codes
	}
	// Only the schema group missing: informative first, critical after it was
	// seen and later removed.
	if got := report(true, false); !slices.Equal(got, []string{health.CodeScriptOutdated}) {
		t.Fatalf("never seen = %v", got)
	}
	if got := report(true, true); len(got) != 0 {
		t.Fatalf("present = %v", got)
	}
	if got := report(true, false); !slices.Equal(got, []string{health.CodeAuditDrift}) {
		t.Fatalf("removed = %v", got)
	}
}
