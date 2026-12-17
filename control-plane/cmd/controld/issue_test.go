package main

import (
	"context"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"testing"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestIssueAgentRecordsCertificateInRegistry(t *testing.T) {
	dir, out := t.TempDir(), filepath.Join(t.TempDir(), "out")
	dbPath := filepath.Join(dir, "controld.db")
	seedDB(t, dbPath, "cli-agent")
	getenv := func(string) string { return "" }
	args := []string{"--instance-id", "cli-agent", "--out", out, "--data-dir", dir, "--db-path", dbPath}
	if err := issueAgent(args, getenv, slog.New(slog.NewTextHandler(io.Discard, nil))); err != nil {
		t.Fatal(err)
	}

	crt, err := os.ReadFile(filepath.Join(out, "client.crt"))
	if err != nil {
		t.Fatal(err)
	}
	leaf := parseLeaf(t, crt)
	st, err := store.Open(dbPath)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = st.Close() }()
	got, err := st.ListCertificates(context.Background(), "cli-agent")
	if err != nil || len(got) != 1 {
		t.Fatalf("registry = %+v err %v, want one entry", got, err)
	}
	if got[0].Serial != ca.SerialHex(leaf) || got[0].Kind != store.CertKindClient || !got[0].RevokedAt.IsZero() {
		t.Fatalf("registry entry %+v does not match the issued certificate %s", got[0], ca.SerialHex(leaf))
	}
}
