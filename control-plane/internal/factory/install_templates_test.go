package factory

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// The generated installers create the sqlaudit-agent command through the agent
// binary; the uninstallers ask that command to remove itself when no agent is left.
func TestInstallersCreateAndRemoveTheAgentCommand(t *testing.T) {
	sh, ps, e := scriptsFor(t, "inst-01")
	for name, c := range map[string]struct{ script, want string }{
		"install-systemd.sh":    {sh, `if ! "$BUNDLE_DIR/$BINARY_NAME" command install; then`},
		"install-windows.ps1":   {ps, `& $InstallBinary command install`},
		"uninstall-systemd.sh":  {string(e["uninstall-systemd.sh"]), "/usr/bin/sqlaudit-agent command cleanup ||"},
		"uninstall-windows.ps1": {string(e["uninstall-windows.ps1"]), `& $AgentCommand command cleanup`},
	} {
		if !strings.Contains(c.script, c.want) {
			t.Errorf("%s missing %q", name, c.want)
		}
	}
	if !strings.Contains(string(e["uninstall-windows.ps1"]), `Join-Path $env:ProgramFiles 'SQL Audit Platform\bin\sqlaudit-agent.exe'`) {
		t.Error("uninstall-windows.ps1 must call the command by absolute path")
	}
}

// The legacy state is copied as root between folders a service account can write.
func TestSystemdMigrationNeverCopiesThroughALink(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	guard := `if [ -L "$1" ] || [ -L "$2" ]; then`
	at := strings.Index(sh, "copy_missing() {")
	if at < 0 || !strings.HasPrefix(strings.TrimSpace(sh[at+len("copy_missing() {"):]), guard) {
		t.Fatalf("copy_missing must start by refusing links:\n%s", sh)
	}
	h := newSHHarness(t)
	h.seedLegacy("INSTANCE_ID=inst-01\n", true)
	secret := filepath.Join(h.root, "secret")
	h.write(secret, "root only")
	if err := os.Symlink(secret, filepath.Join(h.legacy, "planted")); err != nil {
		t.Skip("symbolic links need privileges here:", err)
	}
	if err, _ := h.run(sh); err != nil {
		t.Fatalf("install failed: %v", err)
	}
	if h.exists(filepath.Join(h.newDir, "planted")) {
		t.Fatal("a planted link was followed")
	}
}

func TestSystemdInstallRunsCommandInstallAndSurvivesItsFailure(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	for _, exit := range []string{"0", "1"} {
		t.Run("exit "+exit, func(t *testing.T) {
			h := newSHHarness(t)
			bin := filepath.Join(h.root, "bundle", "agent-bin")
			h.write(bin, "#!/bin/sh\necho \"agent-bin $*\" >> \"$STUB_LOG\"\nexit "+exit+"\n")
			if err := os.Chmod(bin, 0o755); err != nil {
				t.Fatal(err)
			}
			err, log := h.run(sh)
			if err != nil {
				t.Fatalf("install failed: %v", err)
			}
			if idx(t, log, "restart sqlaudit-agent-inst-01.service") > idx(t, log, "agent-bin command install") {
				t.Fatalf("command created before the service runs:\n%s", log)
			}
			if !h.exists(filepath.Join(h.etc, "sqlaudit-agent-inst-01.service")) {
				t.Fatal("a command failure must not roll the install back")
			}
		})
	}
}
