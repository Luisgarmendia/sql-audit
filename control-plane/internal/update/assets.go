package update

import (
	"encoding/hex"
	"path"
	"strings"
)

// Asset kinds listed in latest.json (same strings as internal/packhost).
const (
	KindPlatformInstaller = "platform-installer"
	KindAgent             = "agent"
	KindControld          = "controld"
)

// Linux release tarball naming: sqlaudit-<product>-<version>-linux-<arch>.tar.gz.
const (
	tarballSuffix       = ".tar.gz"
	controldTarballPref = "sqlaudit-controld-"
	agentTarballPref    = "sqlaudit-agent-"
)

// Asset is one per-OS/arch file of a release, as listed in latest.json. URL is
// resolved by the checker next to the descriptor and is never part of the JSON.
type Asset struct {
	OS     string `json:"os"`
	Arch   string `json:"arch"`
	Kind   string `json:"kind"`
	Name   string `json:"name"`
	SHA256 string `json:"sha256"`
	URL    string `json:"-"`
}

// validAsset reports whether a is well formed and has a kind this build knows.
// Unknown kinds are dropped rather than failing the check so a newer release
// can add kinds without breaking older controld builds.
func validAsset(a Asset) bool {
	if a.OS == "" || a.Arch == "" || a.OS != strings.ToLower(a.OS) || a.Arch != strings.ToLower(a.Arch) {
		return false
	}
	name := a.Name
	if name == "" || name == "." || name == ".." || path.Base(name) != name || strings.ContainsAny(name, "/\\\"\r\n") ||
		strings.ContainsFunc(name, func(r rune) bool { return r < ' ' || r == 0x7f }) {
		return false
	}
	if sum, err := hex.DecodeString(a.SHA256); err != nil || len(sum) != 32 {
		return false
	}
	switch a.Kind {
	case KindPlatformInstaller:
		return true
	case KindControld:
		return strings.HasPrefix(name, controldTarballPref) && strings.HasSuffix(name, tarballSuffix)
	case KindAgent:
		return strings.HasPrefix(name, agentTarballPref) && strings.HasSuffix(name, tarballSuffix)
	}
	return false
}

// HostAsset returns the asset that updates the control plane running on
// goos/goarch: the platform installer on Windows, the controld tarball
// elsewhere.
func (s Status) HostAsset(goos, goarch string) (Asset, bool) {
	kind := KindControld
	if goos == "windows" {
		kind = KindPlatformInstaller
	}
	for _, a := range s.Assets {
		if a.OS == goos && a.Arch == goarch && a.Kind == kind {
			return a, true
		}
	}
	return Asset{}, false
}

// OffersHost reports whether the release can update a host on goos/goarch.
// Windows keeps the legacy installer fields, and a descriptor without assets
// is a pre-multi-platform release, so both always apply. Otherwise the release
// must list the host's controld tarball.
func (s Status) OffersHost(goos, goarch string) bool {
	if goos == "windows" || len(s.Assets) == 0 {
		return true
	}
	_, ok := s.HostAsset(goos, goarch)
	return ok
}
