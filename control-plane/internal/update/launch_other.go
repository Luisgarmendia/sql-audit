//go:build !windows

package update

import "errors"

// launchInstaller is Windows-only: elsewhere the host is not managed by the
// Windows platform installer. Tests inject Applier.Launch.
func launchInstaller(string) error {
	return errors.New("host update apply is only supported on Windows")
}
