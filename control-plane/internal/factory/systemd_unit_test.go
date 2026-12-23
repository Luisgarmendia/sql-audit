package factory

import (
	"strings"
	"testing"
)

// TestSystemdUnitHardeningIsPinned pins the exact hardening set of the agent
// unit. It is the reference L3b (agent-bin install) must reproduce.
func TestSystemdUnitHardeningIsPinned(t *testing.T) {
	sh, _, _ := scriptsFor(t, "inst-01")
	const marker = "<<'UNIT'\n"
	start := strings.Index(sh, marker)
	if start < 0 {
		t.Fatal("unit heredoc not found in install-systemd.sh")
	}
	body := sh[start+len(marker):]
	end := strings.Index(body, "\nUNIT\n")
	if end < 0 {
		t.Fatal("unit heredoc is not terminated")
	}
	var service []string
	in := false
	for _, l := range strings.Split(body[:end], "\n") {
		switch {
		case l == "[Service]":
			in = true
		case strings.HasPrefix(l, "["):
			in = false
		case in && l != "":
			service = append(service, l)
		}
	}
	want := []string{
		"Type=simple",
		"User=sqlaudit",
		"Group=sqlaudit",
		"WorkingDirectory=/opt/sql-audit-platform/agent/inst-01",
		"ExecStart=/opt/sql-audit-platform/agent/inst-01/agent-bin --config /opt/sql-audit-platform/agent/inst-01/agent.conf",
		"Restart=always",
		"RestartSec=5",
		"NoNewPrivileges=true",
		"PrivateTmp=true",
		"ProtectSystem=strict",
		"ProtectHome=true",
		"ReadWritePaths=/opt/sql-audit-platform/agent/inst-01",
	}
	if strings.Join(service, "\n") != strings.Join(want, "\n") {
		t.Fatalf("[Service] section changed:\n got: %q\nwant: %q", service, want)
	}
}
