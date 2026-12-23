package store

import (
	"context"
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

func TestAgentSpecState(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "s.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	at := time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)
	if got, err := s.ListAgentSpecState(ctx); err != nil || len(got) != 0 {
		t.Fatalf("fresh = %+v, %v", got, err)
	}
	code := int32(229)
	msg := "denied"
	st := SpecState{
		ServerSpecs: []ServerSpec{{Name: "SqlAuditPlatform_Server", Enabled: true, ActionGroups: []string{"A", "B"}}},
		DatabaseSpecs: []DatabaseSpec{{Database: "master", Name: "SqlAuditPlatform_DB", Enabled: false,
			Details: []SpecDetail{{ActionName: "EXECUTE", Class: "OBJECT", Schema: "sys", Object: "xp_cmdshell"}}}},
		ConfigErrorCode: &code, ConfigErrorMessage: &msg,
	}
	if err := s.ReplaceAgentSpecState(ctx, "ag1", st, at); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgentSpecState(ctx)
	if err != nil || len(got) != 1 {
		t.Fatalf("got = %+v, %v", got, err)
	}
	g := got["ag1"]
	if !g.ReportedAt.Equal(at) {
		t.Fatalf("reported_at = %v", g.ReportedAt)
	}
	g.ReportedAt = time.Time{}
	if !reflect.DeepEqual(g, st) {
		t.Fatalf("state = %+v, want %+v", g, st)
	}
	// A newer report replaces the previous one.
	if err := s.ReplaceAgentSpecState(ctx, "ag1", SpecState{}, at.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	got, _ = s.ListAgentSpecState(ctx)
	if len(got) != 1 || len(got["ag1"].ServerSpecs) != 0 || !got["ag1"].ReportedAt.Equal(at.Add(time.Minute)) {
		t.Fatalf("after replace = %+v", got)
	}
}

func TestListInstanceCategories(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "s.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = s.Close() }()
	if err := s.CreateInstance(ctx, InstanceRecord{ID: "i1", Name: "i1", Engine: "sqlserver", Categories: "login,ddl"}); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListInstanceCategories(ctx)
	if err != nil || len(got) != 1 || got["i1"] != "login,ddl" {
		t.Fatalf("categories = %+v, %v", got, err)
	}
}
