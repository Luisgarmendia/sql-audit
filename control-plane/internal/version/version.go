// Package version carries the control-plane product version stamped at build time.
package version

import "strings"

// Version is the product version, set at build time with
// -ldflags "-X github.com/sqlaudit/control-plane/internal/version.Version=<version>".
// Builds without an injected version report "dev".
var Version = "dev"

// Current returns the build-time product version, or "dev" when unset or blank.
func Current() string {
	if v := strings.TrimSpace(Version); v != "" {
		return v
	}
	return "dev"
}

// UpdateAvailable reports whether an agent at agentVersion should be updated to
// latestVersion. An empty version, equal versions, and any comparison where
// either side is "dev" are never update-available; otherwise differing versions
// are update-available.
func UpdateAvailable(agentVersion, latestVersion string) bool {
	agentVersion = strings.TrimSpace(agentVersion)
	latestVersion = strings.TrimSpace(latestVersion)
	if agentVersion == "" || latestVersion == "" {
		return false
	}
	if agentVersion == "dev" || latestVersion == "dev" {
		return false
	}
	return agentVersion != latestVersion
}
