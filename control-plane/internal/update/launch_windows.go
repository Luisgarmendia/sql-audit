//go:build windows

package update

import (
	"fmt"
	"os/exec"
	"syscall"
)

// Windows process creation flags: the installer must outlive controld, which
// the installer itself stops, and must not share its console.
const (
	createNewProcessGroup = 0x00000200
	detachedProcess       = 0x00000008
)

// launchInstaller starts the host installer unattended and detached. The
// installer stops the control-plane service, so nothing here may wait for it.
func launchInstaller(installerPath string) error {
	cmd := exec.Command(installerPath, "/quiet")
	cmd.SysProcAttr = &syscall.SysProcAttr{
		CreationFlags: detachedProcess | createNewProcessGroup,
		HideWindow:    true,
	}
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("start installer %s: %w", installerPath, err)
	}
	return cmd.Process.Release()
}
