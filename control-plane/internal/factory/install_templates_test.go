package factory

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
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

func mark(version string) string { return "\x00sqlaudit-agent-version=" + version + ";\x00" }

// Version cases shared by both installers; "" is a binary without a version mark.
var downgradeCases = []struct {
	installed, bundled string
	refused            bool
}{
	{"0.2.1", "0.2.0", true},
	{"0.10.0", "0.9.0", true},
	{"1.0.0", "1.0.0-rc.1", true},
	{"0.2.0", "", true},
	{"0.2.0", "0.2.0", false},
	{"0.2.0-rc.1", "0.2.0", false},
	{"0.1.9", "v0.2.0", false},
	{"", "0.2.0", false},
}

func binaryWith(version string) string {
	if version == "" {
		return "old agent"
	}
	// The bare prefix also sits in a real binary.
	return "ELF sqlaudit-agent-version=\x00" + mark(version) + "tail"
}

func TestSystemdInstallNeverDowngrades(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	for _, c := range downgradeCases {
		t.Run(c.installed+" over "+c.bundled, func(t *testing.T) {
			h := newSHHarness(t)
			installed := filepath.Join(h.newDir, "agent-bin")
			h.write(installed, binaryWith(c.installed))
			h.write(filepath.Join(h.root, "bundle", "agent-bin"), binaryWith(c.bundled))
			err, log := h.run(sh)
			if (err != nil) != c.refused {
				t.Fatalf("refused=%v want %v", err != nil, c.refused)
			}
			if c.refused && (h.read(installed) != binaryWith(c.installed) || strings.Contains(log, "systemctl")) {
				t.Fatalf("a refused install changed the host:\n%s", log)
			}
		})
	}
}

func TestWindowsInstallNeverDowngrades(t *testing.T) {
	powershell, err := exec.LookPath("powershell.exe")
	if err != nil {
		t.Skip("Windows PowerShell not available")
	}
	_, ps, _ := scriptsFor(t, "inst-01")
	from := strings.Index(ps, "function Get-AgentVersion")
	to := strings.Index(ps, "# end of the version guard")
	stop := strings.Index(ps, "Stop-Service")
	if from < 0 || to < from || stop < to {
		t.Fatal("install-windows.ps1 must guard the version before it touches the service")
	}
	for _, c := range downgradeCases {
		t.Run(c.installed+" over "+c.bundled, func(t *testing.T) {
			dir := t.TempDir()
			write := func(name, body string) {
				if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
					t.Fatal(err)
				}
			}
			write("installed.exe", binaryWith(c.installed))
			write("agent-bin", binaryWith(c.bundled))
			script := "$ErrorActionPreference = 'Stop'\n$BundleDir = '" + dir + "'\n$BinaryName = 'agent-bin'\n" +
				"$InstallBinary = Join-Path $BundleDir 'installed.exe'\n" + ps[from:to]
			write("guard.ps1", script)
			out, err := exec.Command(powershell, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
				"-File", filepath.Join(dir, "guard.ps1")).CombinedOutput()
			if (err != nil) != c.refused {
				t.Fatalf("refused=%v want %v: %s", err != nil, c.refused, out)
			}
		})
	}
}

func TestInstallersRequireTheServiceToStayRunning(t *testing.T) {
	sh, ps, _ := scriptsFor(t, "inst-01")
	for name, c := range map[string]struct{ script, want string }{
		"install-systemd.sh":  {sh, "stopped within $holds seconds of starting"},
		"install-windows.ps1": {ps, "stopped within $($i + 1) seconds of starting"},
	} {
		if !strings.Contains(c.script, c.want) {
			t.Errorf("%s missing hold check %q", name, c.want)
		}
	}
	before(t, sh, `systemctl is-active --quiet "$SERVICE_NAME.service"`, "DONE=1")
	before(t, sh, "stopped within $holds seconds of starting", "DONE=1")
	before(t, ps, "sc.exe start $ServiceName", "stopped within $($i + 1) seconds of starting")
	before(t, ps, "stopped within $($i + 1) seconds of starting", "catch {")
}

func TestSystemdInstallRequiresTheUnitToStayActive(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")

	// Success: the first active is followed through the whole hold window.
	h := newSHHarness(t)
	if err, log := h.run(sh); err != nil {
		t.Fatalf("install failed: %v", err)
	} else if got := strings.Count(log, "is-active --quiet sqlaudit-agent-inst-01.service"); got != 5 {
		t.Fatalf("expected 1 start check + 4 hold checks, got %d:\n%s", got, log)
	}

	// A unit that is active once and then stops during the hold rolls back.
	h = newSHHarness(t)
	h.seedLegacy("INSTANCE_ID=inst-01\n", true)
	h.write(filepath.Join(h.root, "bin", "systemctl"), `#!/bin/sh
echo "systemctl $*" >> "$STUB_LOG"
case "$1" in
  is-active)
    n=$(cat "$COUNTER" 2>/dev/null || echo 0)
    n=$((n + 1))
    echo "$n" > "$COUNTER"
    [ "$n" -le 2 ] || exit 3
    ;;
esac
exit 0
`)
	counter := filepath.Join(h.root, "is-active.count")
	err, log := h.run(sh, "COUNTER="+slash(counter))
	if err == nil {
		t.Fatal("install must fail when the unit stops during the hold window")
	}
	if !h.exists(filepath.Join(h.etc, "sqlaudit-agent.service")) ||
		h.exists(filepath.Join(h.etc, "sqlaudit-agent-inst-01.service")) ||
		h.exists(h.newDir) ||
		h.read(filepath.Join(h.legacy, "audit-buffer.dat")) != "legacy-buffer" {
		t.Fatal("a hold failure did not restore the legacy service and remove the partial install")
	}
	if idx(t, log, "stop sqlaudit-agent.service") > idx(t, log, "start sqlaudit-agent.service") {
		t.Fatalf("legacy not restarted after the hold failure:\n%s", log)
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

// A copy of this test binary stands in for sc.exe and agent-bin.exe: with
// FACTORY_STUB_LOG set it only records its name and arguments, as Windows parsed them.
func init() {
	log := os.Getenv("FACTORY_STUB_LOG")
	if log == "" {
		return
	}
	f, err := os.OpenFile(log, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		os.Exit(99)
	}
	name := "agent"
	if strings.EqualFold(filepath.Base(os.Args[0]), "sc.exe") {
		name = "sc"
	}
	args, _ := json.Marshal(os.Args[1:])
	fmt.Fprintf(f, "%s %s\n", name, args)
	_ = f.Close()
	if name == "sc" && len(os.Args) > 1 && os.Args[1] == os.Getenv("FACTORY_STUB_FAIL") {
		os.Exit(1)
	}
	os.Exit(0)
}

// Replaces every command of install-windows.ps1 that reaches the service manager, so
// no real service is read or changed. sc.exe is an alias to the stub by full path.
const windowsStubs = `$ErrorActionPreference = 'Stop'
$env:ProgramFiles = '@ROOT@\Program Files'
Set-Alias -Name 'sc.exe' -Value '@ROOT@\stub\sc.exe'
if ((Get-Command 'sc.exe').CommandType -ne 'Alias') { throw 'sc.exe is not stubbed' }
function Write-Call([string]$Line) { Add-Content -LiteralPath $env:FACTORY_STUB_LOG -Value $Line -Encoding Ascii }
function Get-Service {
    [CmdletBinding()] param([string]$Name)
    if ($PSBoundParameters.ContainsKey('ErrorAction')) {
        if (($env:FACTORY_STUB_EXISTING -split ',') -contains $Name) { [pscustomobject]@{ Status = 'Stopped' } }
    } elseif ($env:FACTORY_STUB_STOP_AFTER) {
        $seen = 0
        if (Test-Path -LiteralPath $env:FACTORY_STUB_COUNTER) { $seen = [int](Get-Content -LiteralPath $env:FACTORY_STUB_COUNTER) }
        $seen++
        Set-Content -LiteralPath $env:FACTORY_STUB_COUNTER -Value $seen
        if ($seen -ge [int]$env:FACTORY_STUB_STOP_AFTER) { [pscustomobject]@{ Status = 'Stopped' } }
        else { [pscustomobject]@{ Status = $env:FACTORY_STUB_STATUS } }
    } else {
        [pscustomobject]@{ Status = $env:FACTORY_STUB_STATUS }
    }
}
function Stop-Service { [CmdletBinding()] param([string]$Name, [switch]$Force) Write-Call "Stop-Service $Name" }
function Start-Service { [CmdletBinding()] param([string]$Name) Write-Call "Start-Service $Name" }
function Start-Sleep { param($Seconds) }
function icacls { $global:LASTEXITCODE = 0 }
& '@ROOT@\bundle dir\install-windows.ps1'
`

// Runs the generated installer on every PowerShell of this host and compares the
// calls that would reach the service manager.
func TestWindowsInstallServiceCalls(t *testing.T) {
	if runtime.GOOS != "windows" {
		t.Skip("needs Windows PowerShell")
	}
	st := newFactoryStore(t)
	registerTestInstance(t, st, "inst-01")
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), Options{
		GRPCAdvertiseAddr: "https://controld.example:9443",
		AgentBinary:       fakeAgentBinary,
		AgentBinaryName:   "agent-bin.exe",
		MasterKey:         prepKey,
	}, "inst-01", &buf); err != nil {
		t.Fatal(err)
	}
	ps := string(readZip(t, buf.Bytes())["install-windows.ps1"])
	self, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	const svc, legacy = "SqlAuditAgent$inst-01", "SqlAuditAgent"
	sc := func(args ...string) string {
		b, _ := json.Marshal(args)
		return "sc " + string(b)
	}
	for _, shell := range []string{"powershell.exe", "pwsh.exe"} {
		for _, c := range []struct {
			name, existing, status, fail, stopAfter string
			legacy, failed                          bool
		}{
			{name: "fresh install", status: "Running"},
			{name: "re-run repairs an existing service", existing: svc, status: "Running"},
			{name: "start fails", status: "Running", fail: "start", failed: true},
			{name: "never Running restores legacy", existing: legacy, status: "Stopped", legacy: true, failed: true},
			{name: "stops during the hold restores legacy", existing: legacy, status: "Running", stopAfter: "3", legacy: true, failed: true},
		} {
			t.Run(shell+" "+c.name, func(t *testing.T) {
				path, err := exec.LookPath(shell)
				if err != nil {
					t.Skip(shell + " not available")
				}
				root := t.TempDir()
				write := func(name, body string) {
					p := filepath.Join(root, name)
					if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
						t.Fatal(err)
					}
					if err := os.WriteFile(p, []byte(body), 0o644); err != nil {
						t.Fatal(err)
					}
				}
				write(`bundle dir\install-windows.ps1`, ps)
				for _, n := range []string{"agent.conf", "client.crt", "client.key", "ca.crt"} {
					write(`bundle dir\`+n, "INSTANCE_ID=inst-01\n")
				}
				copyFile(t, self, filepath.Join(root, "bundle dir", "agent-bin.exe"))
				copyFile(t, self, filepath.Join(root, "stub", "sc.exe"))
				legacyConf := filepath.Join(root, "Program Files", "SQLAuditAgent", "agent.conf")
				if c.legacy {
					write(`Program Files\SQLAuditAgent\agent.conf`, "INSTANCE_ID=inst-01\n")
				}
				write("run.ps1", strings.ReplaceAll(windowsStubs, "@ROOT@", root))

				log := filepath.Join(root, "calls.log")
				cmd := exec.Command(path, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
					"-File", filepath.Join(root, "run.ps1"))
				cmd.Env = append(os.Environ(), "FACTORY_STUB_LOG="+log, "FACTORY_STUB_EXISTING="+c.existing,
					"FACTORY_STUB_STATUS="+c.status, "FACTORY_STUB_FAIL="+c.fail,
					"FACTORY_STUB_STOP_AFTER="+c.stopAfter, "FACTORY_STUB_COUNTER="+filepath.Join(root, "get-service.count"))
				out, err := cmd.CombinedOutput()
				if (err != nil) != c.failed {
					t.Fatalf("failed=%v want %v: %s", err != nil, c.failed, out)
				}

				dir := filepath.Join(root, "Program Files", "SQL Audit Platform", "agent", "inst-01")
				var want []string
				if c.existing == svc {
					want = append(want, "Stop-Service "+svc, sc("delete", svc))
				}
				if c.legacy {
					want = append(want, "Stop-Service "+legacy)
				}
				// The command line and recovery of `agent-bin install` (plan.rs, platform_windows.rs).
				want = append(want,
					sc("create", svc, "binPath=", `"`+dir+`\agent-bin.exe" service --config "`+dir+`\agent.conf"`,
						"start=", "auto", "DisplayName=", "SQL Audit Agent (inst-01)"),
					sc("failure", svc, "reset=", "86400", "actions=", "restart/5000/restart/5000/restart/5000"),
					sc("failureflag", svc, "1"),
					sc("start", svc))
				if c.failed {
					want = append(want, "Stop-Service "+svc, sc("delete", svc))
					if c.legacy {
						want = append(want, "Start-Service "+legacy)
					}
				} else {
					want = append(want, `agent ["command","install"]`)
				}
				calls, err := os.ReadFile(log)
				if err != nil {
					t.Fatalf("no calls recorded: %v: %s", err, out)
				}
				got := strings.Split(strings.TrimSpace(strings.ReplaceAll(string(calls), "\r\n", "\n")), "\n")
				if !slices.Equal(got, want) {
					t.Errorf("calls:\n%s\nwant:\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
				}
				if _, err := os.Stat(dir); (err == nil) == c.failed {
					t.Errorf("install dir present=%v after failed=%v", err == nil, c.failed)
				}
				if c.legacy {
					if _, err := os.Stat(legacyConf); err != nil {
						t.Error("legacy install was removed by a failed migration")
					}
				}
			})
		}
	}
}

func copyFile(t *testing.T, from, to string) {
	t.Helper()
	in, err := os.Open(from)
	if err != nil {
		t.Fatal(err)
	}
	defer in.Close()
	if err := os.MkdirAll(filepath.Dir(to), 0o755); err != nil {
		t.Fatal(err)
	}
	out, err := os.OpenFile(to, os.O_CREATE|os.O_WRONLY, 0o755)
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	if _, err := io.Copy(out, in); err != nil {
		t.Fatal(err)
	}
}
