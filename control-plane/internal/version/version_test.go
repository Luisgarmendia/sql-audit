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
