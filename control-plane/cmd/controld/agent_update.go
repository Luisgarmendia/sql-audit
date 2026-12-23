package main

import (
	"os"
	"path/filepath"
	"runtime"
)

// agentBinaryNameFor is the agent executable name on goos
// (agent/crates/agent-bin/src/plan.rs exe_name).
func agentBinaryNameFor(goos string) string {
	if goos == "windows" {
		return "agent-bin.exe"
	}
	return "agent-bin"
}

// agentBinaryName is the agent executable name for this platform.
func agentBinaryName() string {
	return agentBinaryNameFor(runtime.GOOS)
}

// resolveAgentBinary returns the agent binary served by the update RPCs for
// this host's own platform.
func resolveAgentBinary(configuredDir, exePath string) string {
	return resolveAgentBinaryForAbs(configuredDir, exePath, runtime.GOOS, runtime.GOARCH)
}

// resolveAgentBinaryForAbs is resolveAgentBinaryFor with an absolute result, so
// the served file does not depend on the working directory; a path that cannot
// be made absolute is returned unchanged.
func resolveAgentBinaryForAbs(configuredDir, exePath, goos, goarch string) string {
	return absPath(resolveAgentBinaryFor(configuredDir, exePath, goos, goarch))
}

// absPath makes path absolute; a path that cannot be made absolute is returned
// unchanged.
func absPath(path string) string {
	if abs, err := filepath.Abs(path); err == nil {
		return abs
	}
	return path
}

// resolveAgentBinaryFor returns the agent binary for goos/goarch.
//
// The host installer copies the release agent binary into <data-dir>/agent-bin
// and passes that directory to controld as --agent-binary-dir
// (desktop/src/bin/platform_setup/core.rs, plan.rs). An extracted or portable
// deployment keeps the same agent-bin/ directory next to the controld
// executable, so that layout, resolved from the executable path, is accepted
// too. The configured copy wins when both exist because it is the one the
// installer updates.
//
// Inside either directory the per-platform layout <goos>-<goarch>/<name>
// (linux-amd64/agent-bin, windows-amd64/agent-bin.exe) is preferred. The
// original flat layout <name> is still served, but only for the OS and architecture
// controld itself runs on: a flat file carries no architecture of its own.
// When nothing exists, the path an operator should fill is returned so the RPC
// error names it: the flat file for the host's own platform (as before), the
// per-platform file for any other.
func resolveAgentBinaryFor(configuredDir, exePath, goos, goarch string) string {
	name := agentBinaryNameFor(goos)
	dirs := []string{configuredDir}
	if exePath != "" {
		dirs = append(dirs, filepath.Join(filepath.Dir(exePath), "agent-bin"))
	}
	flatOK := goos == runtime.GOOS && goarch == runtime.GOARCH
	for _, dir := range dirs {
		perPlatform := filepath.Join(dir, goos+"-"+goarch, name)
		if fileExists(perPlatform) {
			return perPlatform
		}
		if flat := filepath.Join(dir, name); flatOK && fileExists(flat) {
			return flat
		}
	}
	if goos == runtime.GOOS && goarch == runtime.GOARCH {
		return filepath.Join(configuredDir, name)
	}
	return filepath.Join(configuredDir, goos+"-"+goarch, name)
}

func fileExists(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir()
}
