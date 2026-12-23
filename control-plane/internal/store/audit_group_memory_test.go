package store

import (
	"context"
	"path/filepath"
	"testing"
)

func TestAuditGroupMemory(t *testing.T) {
	ctx := context.Background()
	s, err := Open(filepath.Join(t.TempDir(), "m.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	want := func(id, value string) {
		t.Helper()
		if got, err := s.AuditGroupMemory(ctx, id); err != nil || got != value {
			t.Fatalf("memory of %s = %q, %v; want %q", id, got, err, value)
		}
	}
	want("a", "")
	for _, v := range []struct{ id, value string }{{"a", "one"}, {"b", "other"}, {"a", "two"}} {
		if err := s.SetAuditGroupMemory(ctx, v.id, v.value); err != nil {
			t.Fatal(err)
		}
	}
	want("a", "two")
	want("b", "other")
	if err := s.DeleteAuditGroupMemory(ctx, "a"); err != nil {
		t.Fatal(err)
	}
	want("a", "")
	want("b", "other")
}
