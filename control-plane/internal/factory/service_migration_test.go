package factory

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func before(t *testing.T, script, first, second string) {
	t.Helper()
	a, b := strings.Index(script, first), strings.LastIndex(script, second)
	if a < 0 || b < 0 {
		t.Fatalf("script missing %q (%d) or %q (%d)", first, a, second, b)
	}
	if a > b {
		t.Fatalf("%q must come before %q", first, second)
	}
}

func TestWindowsMigrationKeepsLegacyUntilTheNewServiceRuns(t *testing.T) {
	_, ps, _ := scriptsFor(t, "inst-01")
	// Legacy service is stopped (not deleted) first, deleted only after the new one is running.
	before(t, ps, "Stop-Service -Name $LegacyServiceName", "Copy-Item (Join-Path $BundleDir $BinaryName)")
	before(t, ps, "sc.exe start $ServiceName", "sc.exe delete $LegacyServiceName")
	before(t, ps, "-ne 'Running'", "sc.exe delete $LegacyServiceName")
	for _, l := range strings.Split(ps, "\n") {
		if strings.Contains(l, "sc.exe delete $LegacyServiceName") && !strings.HasPrefix(strings.TrimSpace(l), "sc.exe") {
			t.Fatalf("unchecked legacy delete: %q", l)
		}
	}
	if i := strings.Index(ps, "Stop-Service -Name $LegacyServiceName"); strings.Contains(ps[i:i+120], "delete") {
		t.Fatal("legacy service deleted at the point it is stopped")
	}
	// Failure before that point restores the legacy service and removes the partial install.
	for _, want := range []string{"catch {", "Start-Service -Name $LegacyServiceName", "throw $failure"} {
		if !strings.Contains(ps, want) {
			t.Fatalf("rollback missing %q", want)
		}
	}
	before(t, ps, "catch {", "Start-Service -Name $LegacyServiceName")
}

func TestWindowsMigrationNeverOverwritesNewInstanceData(t *testing.T) {
	_, ps, _ := scriptsFor(t, "inst-01")
	if strings.Contains(ps, "Move-Item") {
		t.Fatal("state must be copied, not moved")
	}
	if !strings.Contains(ps, "-ceq $InstanceId") || strings.Contains(ps, "-eq $InstanceId") {
		t.Fatal("instance ids must be compared case-sensitively (-ceq)")
	}
	// The state copier only creates missing targets.
	if !strings.Contains(ps, "if (-not (Test-Path -LiteralPath $target))") {
		t.Fatal("state copy does not skip existing targets")
	}
}

func TestWindowsLegacyIsDetectedByConfEvenWithoutService(t *testing.T) {
	_, ps, _ := scriptsFor(t, "inst-01")
	if !strings.Contains(ps, "$legacyInstance -ceq $InstanceId") {
		t.Fatal("legacy detection is not by agent.conf INSTANCE_ID")
	}
	if strings.Contains(ps, "(Get-Service -Name $LegacyServiceName -ErrorAction SilentlyContinue) -and $legacyInstance") {
		t.Fatal("detection still requires the legacy service to exist")
	}
}

func TestSystemdMigrationKeepsLegacyUntilTheNewServiceRuns(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	before(t, sh, `systemctl stop "$LEGACY_SERVICE_NAME.service"`, `install -m 0755 -o root -g root "$BUNDLE_DIR/$BINARY_NAME"`)
	before(t, sh, `systemctl restart "$SERVICE_NAME.service"`, `systemctl disable "$LEGACY_SERVICE_NAME.service"`)
	before(t, sh, `is-active --quiet "$SERVICE_NAME.service"`, `rm -f "/etc/systemd/system/$LEGACY_SERVICE_NAME.service"`)
	if strings.Contains(sh, "mv ") {
		t.Fatal("state must be copied, never moved")
	}
	if !strings.Contains(sh, "trap ") || !strings.Contains(sh, `systemctl start "$LEGACY_SERVICE_NAME.service"`) {
		t.Fatal("no rollback that restarts the legacy service")
	}
	if !strings.Contains(sh, `tr -d '\r'`) || !strings.Contains(sh, "BOM") {
		t.Fatal("INSTANCE_ID extractor does not strip CR and BOM")
	}
}

func TestUninstallScriptsAlsoRemoveASameInstanceLegacyService(t *testing.T) {
	_, _, e := scriptsFor(t, "inst-01")
	sh, ps := string(e["uninstall-systemd.sh"]), string(e["uninstall-windows.ps1"])
	for _, want := range []string{"LEGACY_SERVICE_NAME=sqlaudit-agent\n", `"$legacy_instance" = "$INSTANCE_ID"`, `tr -d '\r'`} {
		if !strings.Contains(sh, want) {
			t.Errorf("uninstall-systemd.sh missing %q", want)
		}
	}
	for _, want := range []string{"$LegacyServiceName = 'SqlAuditAgent'", "$legacyInstance -ceq $InstanceId", "sc.exe delete $LegacyServiceName"} {
		if !strings.Contains(ps, want) {
			t.Errorf("uninstall-windows.ps1 missing %q", want)
		}
	}
	before(t, ps, "$legacyInstance -ceq $InstanceId", "sc.exe delete $LegacyServiceName")
}

func TestScriptsParse(t *testing.T) {
	sh, ps, e := scriptsFor(t, "inst-01")
	dir := t.TempDir()
	scripts := map[string]string{
		"i.sh": sh, "u.sh": string(e["uninstall-systemd.sh"]),
		"i.ps1": ps, "u.ps1": string(e["uninstall-windows.ps1"]),
	}
	for name, body := range scripts {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if shPath, err := exec.LookPath("sh"); err == nil {
		for _, n := range []string{"i.sh", "u.sh"} {
			if out, err := exec.Command(shPath, "-n", filepath.ToSlash(filepath.Join(dir, n))).CombinedOutput(); err != nil {
				t.Errorf("sh -n %s: %v\n%s", n, err, out)
			}
		}
	} else {
		t.Log("sh not available; skipping sh -n")
	}
	if psPath, err := exec.LookPath("powershell"); err == nil && runtime.GOOS == "windows" {
		for _, n := range []string{"i.ps1", "u.ps1"} {
			cmd := `$e=$null;$t=$null;[void][System.Management.Automation.Language.Parser]::ParseFile('` + filepath.Join(dir, n) + `',[ref]$t,[ref]$e); if($e){$e|%{$_.Message}; exit 1}`
			if out, err := exec.Command(psPath, "-NoProfile", "-Command", cmd).CombinedOutput(); err != nil {
				t.Errorf("powershell parse %s: %v\n%s", n, err, out)
			}
		}
	} else {
		t.Log("powershell not available; skipping parse")
	}
}
