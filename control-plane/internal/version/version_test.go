package version_test

import (
	"testing"

	"github.com/sqlaudit/control-plane/internal/version"
)

func TestDefaultVersionIsDev(t *testing.T) {
	if version.Version != "dev" {
		t.Fatalf("Version = %q, want dev", version.Version)
	}
	if got := version.Current(); got != "dev" {
		t.Fatalf("Current() = %q, want dev", got)
	}
}

func TestCurrentUsesInjectedVersion(t *testing.T) {
	prev := version.Version
	t.Cleanup(func() { version.Version = prev })

	tests := []struct {
		name     string
		injected string
		want     string
	}{
		{"product version", "0.1.6", "0.1.6"},
		{"empty falls back to dev", "", "dev"},
		{"blank falls back to dev", "   ", "dev"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			version.Version = tt.injected
			if got := version.Current(); got != tt.want {
				t.Fatalf("Current() = %q, want %q", got, tt.want)
			}
		})
	}
}

func TestStrictlyNewer(t *testing.T) {
	tests := []struct {
		name    string
		latest  string
		current string
		want    bool
	}{
		{"equal", "0.1.6", "0.1.6", false},
		{"older patch", "0.1.5", "0.1.6", false},
		{"newer patch", "0.1.7", "0.1.6", true},
		{"newer minor", "0.2.0", "0.1.9", true},
		{"newer major", "1.0.0", "0.99.99", true},
		{"leading v latest", "v0.1.7", "0.1.6", true},
		{"leading v current", "0.1.7", "v0.1.6", true},
		{"leading v both", "v0.1.7", "v0.1.6", true},
		{"uppercase V is not a semver prefix", "V0.1.7", "0.1.6", false},
		{"surrounding whitespace", " v0.1.7 ", " 0.1.6 ", true},
		{"numeric not lexical", "0.10.0", "0.9.0", true},
		{"prerelease is older than release", "1.0.0-rc.1", "1.0.0", false},
		{"release is newer than prerelease", "1.0.0", "1.0.0-rc.1", true},
		{"prerelease numeric order", "1.0.0-rc.2", "1.0.0-rc.10", false},
		{"prerelease numeric is below alpha", "1.0.0-1", "1.0.0-alpha", false},
		{"build metadata is ignored", "1.0.0+build.2", "1.0.0+build.1", false},
		{"dev latest", "dev", "0.1.6", false},
		{"dev current", "0.1.6", "dev", false},
		{"both dev", "dev", "dev", false},
		{"empty latest", "", "0.1.6", false},
		{"empty current", "0.1.6", "", false},
		{"unparsable latest", "latest", "0.1.6", false},
		{"unparsable current", "0.1.6", "next", false},
		{"two components", "1.2", "1.0.0", false},
		{"four components", "1.2.3.4", "1.0.0", false},
		{"leading zero", "01.2.3", "1.0.0", false},
		{"empty prerelease", "1.0.0-", "1.0.0", false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := version.StrictlyNewer(tt.latest, tt.current); got != tt.want {
				t.Fatalf("StrictlyNewer(%q, %q) = %v, want %v", tt.latest, tt.current, got, tt.want)
			}
		})
	}
}

func TestUpdateAvailable(t *testing.T) {
	tests := []struct {
		name          string
		agentVersion  string
		latestVersion string
		want          bool
	}{
		{"equal versions", "0.1.6", "0.1.6", false},
		{"old crate version differs", "0.1.0", "0.1.6", true},
		{"empty agent version", "", "0.1.6", false},
		{"blank agent version", "  ", "0.1.6", false},
		{"agent dev", "dev", "0.1.6", false},
		{"control plane dev", "0.1.0", "dev", false},
		{"both dev", "dev", "dev", false},
		{"empty control plane version", "0.1.0", "", false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := version.UpdateAvailable(tt.agentVersion, tt.latestVersion); got != tt.want {
				t.Fatalf("UpdateAvailable(%q, %q) = %v, want %v", tt.agentVersion, tt.latestVersion, got, tt.want)
			}
		})
	}
}
