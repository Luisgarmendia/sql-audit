package main

import (
	"context"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"testing"

	"github.com/sqlaudit/control-plane/internal/store"
)

func seedDB(t *testing.T, dbPath, id string) {
	t.Helper()
	st, err := store.Open(dbPath)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = st.Close() }()
	if err := st.SaveInstance(context.Background(), store.InstanceRecord{ID: id, Name: id, Engine: "sqlserver", Host: "h", Port: 1433}); err != nil {
		t.Fatal(err)
	}
}

func TestIssueAgentDefaultsDBToDataDirAndRequiresExistingDBAndInstance(t *testing.T) {
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	getenv := func(string) string { return "" }

	t.Run("missing database", func(t *testing.T) {
		dir, out := t.TempDir(), filepath.Join(t.TempDir(), "out")
		err := issueAgent([]string{"--instance-id", "a", "--out", out, "--data-dir", dir}, getenv, log)
		if err == nil {
			t.Fatal("issue-agent succeeded without a database")
		}
		if _, serr := os.Stat(filepath.Join(dir, "controld.db")); serr == nil {
			t.Fatal("database created by issue-agent")
		}
		if _, serr := os.Stat(out); serr == nil {
			t.Fatal("output directory created")
		}
		if entries, _ := os.ReadDir(dir); len(entries) != 0 {
			t.Fatalf("data dir not empty after failure: %v", entries)
		}
	})

	t.Run("unknown instance", func(t *testing.T) {
		dir, out := t.TempDir(), filepath.Join(t.TempDir(), "out")
		seedDB(t, filepath.Join(dir, "controld.db"), "known")
		before, _ := os.ReadDir(dir)
		err := issueAgent([]string{"--instance-id", "ghost", "--out", out, "--data-dir", dir}, getenv, log)
		if err == nil {
			t.Fatal("issue-agent succeeded for an unknown instance")
		}
		if _, serr := os.Stat(out); serr == nil {
			t.Fatal("output directory created")
		}
		if after, _ := os.ReadDir(dir); len(after) != len(before) {
			t.Fatalf("data dir changed: %v -> %v", before, after)
		}
	})

	t.Run("db defaults to data dir", func(t *testing.T) {
		dir, out := t.TempDir(), filepath.Join(t.TempDir(), "out")
		seedDB(t, filepath.Join(dir, "controld.db"), "known")
		if err := issueAgent([]string{"--instance-id", "known", "--out", out, "--data-dir", dir}, getenv, log); err != nil {
			t.Fatal(err)
		}
		if _, err := os.Stat(filepath.Join(out, "client.crt")); err != nil {
			t.Fatal(err)
		}
	})
}
