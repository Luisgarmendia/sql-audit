package factory

import (
	"slices"
	"testing"
)

func TestExpectedServerGroups(t *testing.T) {
	t.Run("login category", func(t *testing.T) {
		g := ExpectedServerGroups("login", 0)
		want := []string{"FAILED_LOGIN_GROUP", "SUCCESSFUL_LOGIN_GROUP"}
		if !slices.Equal(g.Required, want) || !slices.Equal(g.Allowed, want) {
			t.Fatalf("groups = %+v, want %v", g, want)
		}
	})
	t.Run("empty categories select all", func(t *testing.T) {
		g := ExpectedServerGroups("", 15)
		for _, w := range []string{"SCHEMA_OBJECT_ACCESS_GROUP", "AUDIT_CHANGE_GROUP", "SUCCESSFUL_LOGIN_GROUP", sensitivityGroup} {
			if !slices.Contains(g.Required, w) {
				t.Fatalf("required misses %s: %v", w, g.Required)
			}
		}
	})
	t.Run("sensitivity needs 2019 but is always allowed for ddl", func(t *testing.T) {
		for _, major := range []int{0, 14} {
			g := ExpectedServerGroups("ddl", major)
			if slices.Contains(g.Required, sensitivityGroup) || !slices.Contains(g.Allowed, sensitivityGroup) {
				t.Fatalf("major %d: %+v", major, g)
			}
		}
		if !slices.Contains(ExpectedServerGroups("ddl", 15).Required, sensitivityGroup) {
			t.Fatal("2019 must require the sensitivity group")
		}
	})
	t.Run("sensitivity is not allowed without ddl", func(t *testing.T) {
		if slices.Contains(ExpectedServerGroups("login", 15).Allowed, sensitivityGroup) {
			t.Fatal("login must not allow the sensitivity group")
		}
	})
	t.Run("no duplicates", func(t *testing.T) {
		g := ExpectedServerGroups("ddl,ddl,admin", 15)
		s := slices.Clone(g.Required)
		slices.Sort(s)
		if len(slices.Compact(s)) != len(s) {
			t.Fatalf("duplicates in %v", g.Required)
		}
	})
}
