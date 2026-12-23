package factory

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// shHarness runs the generated install-systemd.sh against a scratch root with
// stubbed systemctl/id/useradd/install/chown, so migration order, rollback and
// the INSTANCE_ID extractor are executed for real.
type shHarness struct {
	t                   *testing.T
	root                string
	etc, legacy, newDir string
}

func slash(p string) string { return filepath.ToSlash(p) }

func newSHHarness(t *testing.T) *shHarness {
	t.Helper()
	if _, err := exec.LookPath("sh"); err != nil {
		t.Skip("sh not available")
	}
	root := t.TempDir()
	h := &shHarness{t: t, root: root, etc: filepath.Join(root, "etc"), legacy: filepath.Join(root, "legacy"), newDir: filepath.Join(root, "new")}
	for _, d := range []string{h.etc, filepath.Join(root, "bin"), filepath.Join(root, "bundle")} {
		if err := os.MkdirAll(d, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	stub := func(name, body string) {
		if err := os.WriteFile(filepath.Join(root, "bin", name), []byte("#!/bin/sh\n"+body), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	stub("id", "echo 0\n")
	stub("useradd", "exit 0\n")
	stub("chown", "exit 0\n")
	stub("sleep", "exit 0\n")
	stub("systemctl", `echo "systemctl $*" >> "$STUB_LOG"
case "$1" in
  restart) [ -z "${FAIL_RESTART:-}" ] || exit 1 ;;
  is-active) [ -z "${FAIL_ACTIVE:-}" ] || exit 1 ;;
esac
exit 0
`)
	stub("install", `while [ "$#" -gt 2 ]; do case "$1" in -m|-o|-g) shift 2 ;; *) shift ;; esac; done
cp "$1" "$2"
`)
	for name, body := range map[string]string{"agent-bin": "bin", "client.crt": "crt", "client." + "key": "k", "ca.crt": "ca", "agent.conf": "INSTANCE_ID=inst-01\n"} {
		h.write(filepath.Join(root, "bundle", name), body)
	}
	return h
}

func (h *shHarness) write(path, body string) {
	h.t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		h.t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(body), 0o644); err != nil {
		h.t.Fatal(err)
	}
}

func (h *shHarness) read(path string) string {
	b, err := os.ReadFile(path)
	if err != nil {
		return "<missing>"
	}
	return string(b)
}

func (h *shHarness) exists(path string) bool { _, err := os.Stat(path); return err == nil }

// run executes the script (rewritten to the scratch root) and returns the
// script's error and the systemctl call log.
func (h *shHarness) run(script string, env ...string) (error, string) {
	h.t.Helper()
	script = strings.NewReplacer(
		"/etc/systemd/system", slash(h.etc),
		legacyLinuxInstallDir, slash(h.legacy),
		linuxInstallRoot+"/inst-01", slash(h.newDir),
	).Replace(script)
	path := filepath.Join(h.root, "bundle", "install-systemd.sh")
	h.write(path, script)
	log := filepath.Join(h.root, "log")
	_ = os.WriteFile(log, nil, 0o644)
	cmd := exec.Command("sh", slash(path))
	cmd.Env = append(os.Environ(), "PATH="+slash(filepath.Join(h.root, "bin"))+string(os.PathListSeparator)+os.Getenv("PATH"), "STUB_LOG="+slash(log))
	cmd.Env = append(cmd.Env, env...)
	out, err := cmd.CombinedOutput()
	if err != nil {
		h.t.Logf("script output:\n%s", out)
	}
	return err, h.read(log)
}

func (h *shHarness) seedLegacy(conf string, withUnit bool) {
	h.write(filepath.Join(h.legacy, "agent.conf"), conf)
	h.write(filepath.Join(h.legacy, "client."+"key"), "oldsecret")
	h.write(filepath.Join(h.legacy, "agent-bin"), "oldbin")
	h.write(filepath.Join(h.legacy, "audit-buffer.dat"), "legacy-buffer")
	h.write(filepath.Join(h.legacy, "audit-buffer.dat.cursor"), "42")
	h.write(filepath.Join(h.legacy, "sub", "state.json"), "{}")
	if withUnit {
		h.write(filepath.Join(h.etc, "sqlaudit-agent.service"), "[Unit]\n")
	}
}

func idx(t *testing.T, log, s string) int {
	t.Helper()
	i := strings.Index(log, s)
	if i < 0 {
		t.Fatalf("log missing %q:\n%s", s, log)
	}
	return i
}

func TestSystemdHarnessMigratesBOMCRLFLegacyAndKeepsNewData(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	h := newSHHarness(t)
	h.seedLegacy("\xef\xbb\xbfINSTANCE_ID=inst-01\r\nSOURCE=sqlserver\r\n", true)
	h.write(filepath.Join(h.newDir, "audit-buffer.dat"), "new-buffer")

	err, log := h.run(sh)
	if err != nil {
		t.Fatalf("install failed: %v", err)
	}
	if got := h.read(filepath.Join(h.newDir, "audit-buffer.dat")); got != "new-buffer" {
		t.Fatalf("new instance data overwritten: %q", got)
	}
	if got := h.read(filepath.Join(h.newDir, "audit-buffer.dat.cursor")); got != "42" {
		t.Fatalf("cursor not carried over: %q", got)
	}
	if got := h.read(filepath.Join(h.newDir, "sub", "state.json")); got != "{}" {
		t.Fatalf("directory state not merged: %q", got)
	}
	if h.exists(filepath.Join(h.etc, "sqlaudit-agent.service")) {
		t.Fatal("legacy unit still present after a successful migration")
	}
	if !(idx(t, log, "stop sqlaudit-agent.service") < idx(t, log, "restart sqlaudit-agent-inst-01.service") &&
		idx(t, log, "restart sqlaudit-agent-inst-01.service") < idx(t, log, "disable sqlaudit-agent.service")) {
		t.Fatalf("wrong order:\n%s", log)
	}
}

func TestSystemdHarnessFailureRestoresLegacyAndRemovesPartialInstall(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	h := newSHHarness(t)
	h.seedLegacy("INSTANCE_ID=inst-01\n", true)

	err, log := h.run(sh, "FAIL_RESTART=1")
	if err == nil {
		t.Fatal("install must exit non-zero when the new service cannot start")
	}
	if !h.exists(filepath.Join(h.etc, "sqlaudit-agent.service")) || h.read(filepath.Join(h.legacy, "audit-buffer.dat")) != "legacy-buffer" ||
		!h.exists(filepath.Join(h.legacy, "agent.conf")) || h.read(filepath.Join(h.legacy, "client."+"key")) != "oldsecret" {
		t.Fatal("legacy service or files were lost")
	}
	if h.exists(h.newDir) || h.exists(filepath.Join(h.etc, "sqlaudit-agent-inst-01.service")) {
		t.Fatal("partial new install left behind")
	}
	if idx(t, log, "stop sqlaudit-agent.service") > idx(t, log, "start sqlaudit-agent.service") {
		t.Fatalf("legacy not restarted:\n%s", log)
	}
	if strings.Contains(log, "disable sqlaudit-agent.service") {
		t.Fatal("legacy was disabled before the new service ran")
	}

	// A re-run after the failure completes the migration.
	if err, _ = h.run(sh); err != nil {
		t.Fatalf("re-run failed: %v", err)
	}
	if h.exists(filepath.Join(h.etc, "sqlaudit-agent.service")) || h.read(filepath.Join(h.newDir, "audit-buffer.dat")) != "legacy-buffer" {
		t.Fatal("re-run did not complete the migration")
	}
}

func TestSystemdHarnessFinishesALeftoverMigrationWithoutLegacyUnit(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	h := newSHHarness(t)
	h.seedLegacy("INSTANCE_ID=inst-01\n", false)
	if err, _ := h.run(sh); err != nil {
		t.Fatalf("install failed: %v", err)
	}
	if h.read(filepath.Join(h.newDir, "audit-buffer.dat")) != "legacy-buffer" || h.exists(filepath.Join(h.legacy, "agent.conf")) {
		t.Fatal("leftover legacy directory was not migrated and cleaned")
	}
}

func TestSystemdHarnessLeavesAnotherInstancesLegacyAlone(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	h := newSHHarness(t)
	h.seedLegacy("INSTANCE_ID=other\n", true)
	err, log := h.run(sh)
	if err != nil {
		t.Fatalf("install failed: %v", err)
	}
	if strings.Contains(log, "sqlaudit-agent.service") || !h.exists(filepath.Join(h.etc, "sqlaudit-agent.service")) ||
		h.read(filepath.Join(h.legacy, "audit-buffer.dat")) != "legacy-buffer" {
		t.Fatalf("another instance's legacy install was touched:\n%s", log)
	}
}
