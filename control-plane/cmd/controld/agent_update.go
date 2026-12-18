package main

import (
	"os"
	"path/filepath"
	"runtime"
)

// agentBinaryName is the agent executable name for this platform
// (agent/crates/agent-bin/src/plan.rs exe_name).
func agentBinaryName() string {
	if runtime.GOOS == "windows" {
		return "agent-bin.exe"
	}
	return "agent-bin"
}

// resolveAgentBinary returns the agent binary served by the update RPCs.
//
// The host installer copies the release agent binary into <data-dir>/agent-bin
// and passes that directory to controld as --agent-binary-dir
// (desktop/src/bin/platform_setup/core.rs, plan.rs). An extracted or portable
// deployment keeps the same agent-bin/ directory next to the controld
// executable, so that layout, resolved from the executable path, is accepted
// too. The configured copy wins when both exist because it is the one the
// installer updates. When neither exists it is returned so the RPC error names
// the installed location.
func resolveAgentBinary(configuredDir, exePath string) string {
	return absPath(resolveAgentBinaryPath(configuredDir, exePath))
}

// absPath makes path absolute so the served file does not depend on the working
// directory; a path that cannot be made absolute is returned unchanged.
func absPath(path string) string {
	if abs, err := filepath.Abs(path); err == nil {
		return abs
	}
	return path
}

func resolveAgentBinaryPath(configuredDir, exePath string) string {
	name := agentBinaryName()
	configured := filepath.Join(configuredDir, name)
	if fileExists(configured) {
		return configured
	}
	if exePath != "" {
		adjacent := filepath.Join(filepath.Dir(exePath), "agent-bin", name)
		if fileExists(adjacent) {
			return adjacent
		}
	}
	return configured
}

func fileExists(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir()
}
