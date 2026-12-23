package factory

import (
	"bytes"
	"context"
	"strings"
	"testing"
)

func scriptsFor(t *testing.T, id string) (systemd, windows string, entries map[string][]byte) {
	t.Helper()
	st := newFactoryStore(t)
	registerTestInstance(t, st, id)
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), Options{
		GRPCAdvertiseAddr: "https://controld.example:9443",
		AgentBinary:       fakeAgentBinary,
		MasterKey:         prepKey,
	}, id, &buf); err != nil {
		t.Fatal(err)
	}
	e := readZip(t, buf.Bytes())
	return string(e["install-systemd.sh"]), string(e["install-windows.ps1"]), e
}

func TestInstallScriptsUsePerInstanceNamesAndDirs(t *testing.T) {
	sh, ps, _ := scriptsFor(t, "inst-01")
	for _, want := range []string{
		"SERVICE_NAME=sqlaudit-agent-inst-01\n",
		"INSTALL_DIR=/opt/sql-audit-platform/agent/inst-01\n",
		"ExecStart=/opt/sql-audit-platform/agent/inst-01/agent-bin --config /opt/sql-audit-platform/agent/inst-01/agent.conf",
	} {
		if !strings.Contains(sh, want) {
			t.Errorf("install-systemd.sh missing %q", want)
		}
	}
	for _, want := range []string{
		"$ServiceName = 'SqlAuditAgent$inst-01'\n",
		"$InstallDir = Join-Path $env:ProgramFiles 'SQL Audit Platform\\agent\\inst-01'\n",
	} {
		if !strings.Contains(ps, want) {
			t.Errorf("install-windows.ps1 missing %q", want)
		}
	}
}

func TestUninstallScriptsRemoveOnlyTheirInstance(t *testing.T) {
	_, _, e := scriptsFor(t, "inst-01")
	sh, ps := string(e["uninstall-systemd.sh"]), string(e["uninstall-windows.ps1"])
	for _, want := range []string{
		"SERVICE_NAME=sqlaudit-agent-inst-01\n",
		"INSTALL_DIR=/opt/sql-audit-platform/agent/inst-01\n",
		"--keep-data",
	} {
		if !strings.Contains(sh, want) {
			t.Errorf("uninstall-systemd.sh missing %q", want)
		}
	}
	for _, want := range []string{
		"$ServiceName = 'SqlAuditAgent$inst-01'\n",
		"'SQL Audit Platform\\agent\\inst-01'",
		"-KeepData",
	} {
		if !strings.Contains(ps, want) {
			t.Errorf("uninstall-windows.ps1 missing %q", want)
		}
	}
	if strings.Contains(ps, "Remove-Item -Recurse -Force (Join-Path $env:ProgramFiles 'SQL Audit Platform')") {
		t.Fatal("windows uninstall removes the shared platform directory")
	}
}

func TestUninstallScriptsAreInTheBundleAndReserved(t *testing.T) {
	for _, name := range []string{"uninstall-systemd.sh", "uninstall-windows.ps1"} {
		if !reservedBundleNames[name] {
			t.Errorf("%s is not a reserved bundle name", name)
		}
	}
}

func TestInstallScriptsOfDifferentInstancesDoNotShareNames(t *testing.T) {
	shA, psA, _ := scriptsFor(t, "inst-01")
	shB, psB, _ := scriptsFor(t, "inst-02")
	if strings.Contains(shB, "inst-01") || strings.Contains(psB, "inst-01") ||
		strings.Contains(shA, "inst-02") || strings.Contains(psA, "inst-02") {
		t.Fatal("a script mentions another instance")
	}
	for _, ps := range []string{psA, psB} {
		for _, l := range strings.Split(ps, "\n") {
			if !strings.Contains(l, "sc.exe delete") || strings.HasPrefix(strings.TrimSpace(l), "if ($LASTEXITCODE") {
				continue
			}
			if !strings.Contains(l, "sc.exe delete $ServiceName") && !strings.Contains(l, "sc.exe delete $LegacyServiceName") {
				t.Fatalf("sc.exe delete targets an unexpected name: %q", l)
			}
		}
	}
}
