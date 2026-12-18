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

// StrictlyNewer reports whether latest is a strictly newer semantic version
// than current. A leading "v" is accepted on either side; "dev", empty and
// unparsable versions are never newer. Build metadata is ignored for precedence
// and prereleases sort below their release, as semver specifies.
func StrictlyNewer(latest, current string) bool {
	l, ok := parseSemver(latest)
	if !ok {
		return false
	}
	c, ok := parseSemver(current)
	if !ok {
		return false
	}
	return compareSemver(l, c) > 0
}

// semver is a parsed semantic version. Build metadata is validated but not
// kept because it does not affect precedence.
type semver struct {
	major, minor, patch uint64
	prerelease          []string
}

func parseSemver(v string) (semver, bool) {
	v = strings.TrimSpace(v)
	if len(v) > 1 && v[0] == 'v' {
		v = v[1:]
	}
	if v == "" {
		return semver{}, false
	}
	if i := strings.IndexByte(v, '+'); i >= 0 {
		if !validSemverIdentifiers(v[i+1:], false) {
			return semver{}, false
		}
		v = v[:i]
	}
	var pre []string
	if i := strings.IndexByte(v, '-'); i >= 0 {
		if !validSemverIdentifiers(v[i+1:], true) {
			return semver{}, false
		}
		pre = strings.Split(v[i+1:], ".")
		v = v[:i]
	}
	parts := strings.Split(v, ".")
	if len(parts) != 3 {
		return semver{}, false
	}
	var nums [3]uint64
	for i, p := range parts {
		n, ok := semverNumber(p)
		if !ok {
			return semver{}, false
		}
		nums[i] = n
	}
	return semver{major: nums[0], minor: nums[1], patch: nums[2], prerelease: pre}, true
}

// semverNumber parses a numeric version component, rejecting non-digits and
// leading zeroes.
func semverNumber(s string) (uint64, bool) {
	if s == "" || (len(s) > 1 && s[0] == '0') {
		return 0, false
	}
	var n uint64
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return 0, false
		}
		d := uint64(s[i] - '0')
		if n > (^uint64(0)-d)/10 {
			return 0, false
		}
		n = n*10 + d
	}
	return n, true
}

// validSemverIdentifiers validates a dot-separated prerelease or build string.
// Prerelease numeric identifiers must not have leading zeroes.
func validSemverIdentifiers(s string, rejectLeadingZeroes bool) bool {
	if s == "" {
		return false
	}
	for _, ident := range strings.Split(s, ".") {
		if ident == "" {
			return false
		}
		for i := 0; i < len(ident); i++ {
			c := ident[i]
			if (c < '0' || c > '9') && (c < 'a' || c > 'z') && (c < 'A' || c > 'Z') && c != '-' {
				return false
			}
		}
		if rejectLeadingZeroes && isNumericIdentifier(ident) && len(ident) > 1 && ident[0] == '0' {
			return false
		}
	}
	return true
}

func isNumericIdentifier(s string) bool {
	if s == "" {
		return false
	}
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return true
}

func compareSemver(a, b semver) int {
	if c := compareUint(a.major, b.major); c != 0 {
		return c
	}
	if c := compareUint(a.minor, b.minor); c != 0 {
		return c
	}
	if c := compareUint(a.patch, b.patch); c != 0 {
		return c
	}
	return comparePrerelease(a.prerelease, b.prerelease)
}

func compareUint(a, b uint64) int {
	switch {
	case a < b:
		return -1
	case a > b:
		return 1
	}
	return 0
}

func comparePrerelease(a, b []string) int {
	if len(a) == 0 && len(b) == 0 {
		return 0
	}
	if len(a) == 0 {
		return 1
	}
	if len(b) == 0 {
		return -1
	}
	for i := 0; i < len(a) && i < len(b); i++ {
		ai, bi := a[i], b[i]
		aNum, bNum := isNumericIdentifier(ai), isNumericIdentifier(bi)
		switch {
		case aNum && bNum:
			if c := compareNumericIdentifier(ai, bi); c != 0 {
				return c
			}
		case aNum:
			return -1
		case bNum:
			return 1
		default:
			if c := strings.Compare(ai, bi); c != 0 {
				return c
			}
		}
	}
	switch {
	case len(a) < len(b):
		return -1
	case len(a) > len(b):
		return 1
	}
	return 0
}

// compareNumericIdentifier compares numeric identifiers without leading
// zeroes, so a longer digit string is a larger number.
func compareNumericIdentifier(a, b string) int {
	if len(a) != len(b) {
		if len(a) < len(b) {
			return -1
		}
		return 1
	}
	return strings.Compare(a, b)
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
