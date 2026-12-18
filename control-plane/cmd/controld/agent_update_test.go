package main

import (
	"os"
	"path/filepath"
	"testing"
)

func TestResolveAgentBinary(t *testing.T) {
	name := agentBinaryName()
	dir := t.TempDir()
	exePath := filepath.Join(dir, "platform", "controld.exe")
	configuredDir := filepath.Join(dir, "data", "agent-bin")
	configured := filepath.Join(configuredDir, name)
	adjacent := filepath.Join(filepath.Dir(exePath), "agent-bin", name)

	// Neither layout exists: the installed location is named so the RPC error
	// points an operator at the path the host installer should have filled.
	if got := resolveAgentBinary(configuredDir, exePath); got != configured {
		t.Fatalf("missing: got %q, want configured %q", got, configured)
	}

	// A portable/extracted deployment keeps agent-bin next to controld.
	if err := os.MkdirAll(filepath.Dir(adjacent), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(adjacent, []byte("agent"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got := resolveAgentBinary(configuredDir, exePath); got != adjacent {
		t.Fatalf("portable: got %q, want adjacent %q", got, adjacent)
	}

	// The installed copy wins when both exist: it is what the installer updates.
	if err := os.MkdirAll(configuredDir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(configured, []byte("agent"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got := resolveAgentBinary(configuredDir, exePath); got != configured {
		t.Fatalf("installed: got %q, want configured %q", got, configured)
	}
}

func TestResolveAgentBinaryIsAbsolute(t *testing.T) {
	got := resolveAgentBinary(filepath.Join("rel", "agent-bin"), "")
	if !filepath.IsAbs(got) {
		t.Fatalf("got %q, want an absolute path", got)
	}
	if filepath.Base(got) != agentBinaryName() {
		t.Fatalf("got %q, want the agent binary name", got)
	}
}
