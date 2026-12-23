package main

import (
	"os"
	"path/filepath"
	"runtime"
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

func writeFile(t *testing.T, path string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("agent"), 0o600); err != nil {
		t.Fatal(err)
	}
}

func TestResolveAgentBinaryForPlatformLayout(t *testing.T) {
	dir := t.TempDir()
	exePath := filepath.Join(dir, "platform", "controld")
	configuredDir := filepath.Join(dir, "data", "agent-bin")
	linux := filepath.Join(configuredDir, "linux-amd64", "agent-bin")
	windows := filepath.Join(configuredDir, "windows-amd64", "agent-bin.exe")
	flatLinux := filepath.Join(configuredDir, "agent-bin")
	other := "darwin"
	if runtime.GOOS == other {
		other = "linux"
	}

	// Per-OS directories hold one binary per platform.
	writeFile(t, linux)
	writeFile(t, windows)
	if got := resolveAgentBinaryFor(configuredDir, exePath, "linux", "amd64"); got != linux {
		t.Fatalf("linux/amd64 = %q, want %q", got, linux)
	}
	if got := resolveAgentBinaryFor(configuredDir, exePath, "windows", "amd64"); got != windows {
		t.Fatalf("windows/amd64 = %q, want %q", got, windows)
	}

	// The per-OS binary wins over the flat one of the same OS.
	writeFile(t, flatLinux)
	if got := resolveAgentBinaryFor(configuredDir, exePath, "linux", "amd64"); got != linux {
		t.Fatalf("per-OS must win over flat: got %q", got)
	}

	// A platform with no per-OS binary and another arch never gets the flat
	// file (its architecture is unknown); it names the per-OS location.
	wantMissing := filepath.Join(configuredDir, other+"-riscv64", "agent-bin")
	if got := resolveAgentBinaryFor(configuredDir, exePath, other, "riscv64"); got != wantMissing {
		t.Fatalf("missing platform = %q, want %q", got, wantMissing)
	}
}

func TestResolveAgentBinaryForFlatLayoutBackwardCompatible(t *testing.T) {
	dir := t.TempDir()
	configuredDir := filepath.Join(dir, "agent-bin")
	flatWindows := filepath.Join(configuredDir, "agent-bin.exe")
	flatLinux := filepath.Join(configuredDir, "agent-bin")
	writeFile(t, flatWindows)
	writeFile(t, flatLinux)
	if got := resolveAgentBinaryFor(configuredDir, "", "windows", runtime.GOARCH); got != flatWindows {
		t.Fatalf("flat windows = %q, want %q", got, flatWindows)
	}
	if got := resolveAgentBinaryFor(configuredDir, "", "linux", runtime.GOARCH); got != flatLinux {
		t.Fatalf("flat linux = %q, want %q", got, flatLinux)
	}

	// The portable layout next to the executable gets the same per-OS lookup.
	exePath := filepath.Join(dir, "portable", "controld")
	adjacent := filepath.Join(dir, "portable", "agent-bin", "linux-amd64", "agent-bin")
	writeFile(t, adjacent)
	if got := resolveAgentBinaryFor(filepath.Join(dir, "empty"), exePath, "linux", "amd64"); got != adjacent {
		t.Fatalf("portable per-OS = %q, want %q", got, adjacent)
	}
}
