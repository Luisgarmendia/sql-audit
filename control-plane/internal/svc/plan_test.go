package svc

import (
	"errors"
	"flag"
	"strconv"
	"strings"
	"testing"
)

func TestResolveInstallOptions(t *testing.T) {
	baseWindows := InstallOptions{
		InstallDir:     `C:\Program Files\SQL Audit Platform\platform`,
		DataDir:        `C:\ProgramData\SQL Audit Platform\platform`,
		HTTPAddr:       "127.0.0.1:8080",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: `C:\ProgramData\SQL Audit Platform\platform\agent-bin`,
		AdvertiseAddr:  "https://testhost:9443",
	}
	baseUnix := InstallOptions{
		InstallDir:     "/opt/sql-audit-platform/platform",
		DataDir:        "/var/lib/sql-audit-platform/platform",
		HTTPAddr:       "127.0.0.1:8080",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: "/var/lib/sql-audit-platform/platform/agent-bin",
		AdvertiseAddr:  "https://testhost:9443",
	}
	tests := []struct {
		name    string
		args    []string
		host    string
		windows bool
		want    InstallOptions
		wantErr bool
	}{
		{"windows defaults", nil, "testhost", true, baseWindows, false},
		{"unix defaults", nil, "testhost", false, baseUnix, false},
		{"unix flags override and agent dir follows data dir", []string{
			"--install-dir", "/srv/ctl", "--data-dir", "/srv/data",
			"--http-addr", "127.0.0.1:9090", "--grpc-addr", "0.0.0.0:9444",
			"--advertise-addr", "https://ctl.example:9444",
		}, "testhost", false, InstallOptions{
			InstallDir: "/srv/ctl", DataDir: "/srv/data", HTTPAddr: "127.0.0.1:9090",
			GRPCAddr: "0.0.0.0:9444", AgentBinaryDir: "/srv/data/agent-bin",
			AdvertiseAddr: "https://ctl.example:9444",
		}, false},
		{"windows flags with spaces", []string{
			"--install-dir", `D:\SQL Audit Control`, "--data-dir", `D:\SQL Audit Data`,
			"--agent-binary-dir", `E:\Agent Bins`, "--grpc-addr", "0.0.0.0:10443",
		}, "dbhost", true, InstallOptions{
			InstallDir: `D:\SQL Audit Control`, DataDir: `D:\SQL Audit Data`,
			HTTPAddr: "127.0.0.1:8080", GRPCAddr: "0.0.0.0:10443",
			AgentBinaryDir: `E:\Agent Bins`, AdvertiseAddr: "https://dbhost:10443",
		}, false},
		{"http must be loopback", []string{"--http-addr", "0.0.0.0:8080"}, "testhost", false, InstallOptions{}, true},
		{"http must be host port", []string{"--http-addr", "127.0.0.1"}, "testhost", false, InstallOptions{}, true},
		{"grpc must be host port", []string{"--grpc-addr", "9443"}, "testhost", false, InstallOptions{}, true},
		{"advertise must be https", []string{"--advertise-addr", "http://ctl.example:9443"}, "testhost", false, InstallOptions{}, true},
		{"unknown flag", []string{"--nope"}, "testhost", false, InstallOptions{}, true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := resolveInstallOptions(tt.args, tt.host, tt.windows)
			if tt.wantErr {
				if err == nil {
					t.Fatalf("expected error, got %+v", got)
				}
				return
			}
			if err != nil {
				t.Fatalf("resolveInstallOptions: %v", err)
			}
			if got != tt.want {
				t.Fatalf("got  %+v\nwant %+v", got, tt.want)
			}
		})
	}
}

func TestResolveInstallOptionsHelp(t *testing.T) {
	tests := []struct {
		name    string
		windows bool
		want    []string
	}{
		{"unix help shows platform defaults", false, []string{strconv.Quote(UnixDefaultInstallDir), strconv.Quote(UnixDefaultDataDir)}},
		{"windows help shows platform defaults", true, []string{strconv.Quote(WindowsDefaultInstallDir), strconv.Quote(WindowsDefaultDataDir)}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			_, err := resolveInstallOptions([]string{"--help"}, "testhost", tt.windows)
			if !errors.Is(err, flag.ErrHelp) {
				t.Fatalf("expected help error, got %v", err)
			}
			if !strings.Contains(err.Error(), "usage") {
				t.Fatalf("help error missing usage: %v", err)
			}
			for _, want := range tt.want {
				if !strings.Contains(err.Error(), want) {
					t.Fatalf("help missing %q: %v", want, err)
				}
			}
		})
	}
}

func TestBinPathAndFlags(t *testing.T) {
	opts := InstallOptions{
		InstallDir:     `C:\Program Files\SQL Audit Platform\platform`,
		DataDir:        `C:\ProgramData\SQL Audit Platform\platform`,
		HTTPAddr:       "127.0.0.1:8080",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: `C:\ProgramData\SQL Audit Platform\platform\agent-bin`,
		AdvertiseAddr:  "https://ctl.example:9443",
	}
	wantBin := `"C:\Program Files\SQL Audit Platform\platform\controld.exe" service --data-dir "C:\ProgramData\SQL Audit Platform\platform" --http-addr 127.0.0.1:8080 --grpc-addr 0.0.0.0:9443 --agent-binary-dir "C:\ProgramData\SQL Audit Platform\platform\agent-bin" --advertise-addr https://ctl.example:9443`
	t.Run("windows bin path quotes paths with spaces", func(t *testing.T) {
		if got := WindowsBinPath(opts); got != wantBin {
			t.Fatalf("got  %s\nwant %s", got, wantBin)
		}
	})
	t.Run("windows bin path trims trailing separators", func(t *testing.T) {
		trimmed := opts
		trimmed.InstallDir += `\`
		trimmed.DataDir += `\`
		trimmed.AgentBinaryDir += `\`
		if got := WindowsBinPath(trimmed); got != wantBin {
			t.Fatalf("got  %s\nwant %s", got, wantBin)
		}
	})
	t.Run("service flags match bin path order", func(t *testing.T) {
		want := []string{
			"service", "--data-dir", opts.DataDir, "--http-addr", opts.HTTPAddr,
			"--grpc-addr", opts.GRPCAddr, "--agent-binary-dir", opts.AgentBinaryDir,
			"--advertise-addr", opts.AdvertiseAddr,
		}
		got := ServiceFlags(opts)
		if len(got) != len(want) {
			t.Fatalf("got %v want %v", got, want)
		}
		for i := range want {
			if got[i] != want[i] {
				t.Fatalf("flag %d = %q, want %q", i, got[i], want[i])
			}
		}
	})
	t.Run("sc create separates option values", func(t *testing.T) {
		got := SCreateArgs(opts)
		want := []string{"create", ServiceName, "binPath=", wantBin, "start=", "auto", "DisplayName=", DisplayName}
		if len(got) != len(want) {
			t.Fatalf("got %v want %v", got, want)
		}
		for i := range want {
			if got[i] != want[i] {
				t.Fatalf("arg %d = %q, want %q", i, got[i], want[i])
			}
		}
	})
}

func TestSystemdUnit(t *testing.T) {
	opts := InstallOptions{
		InstallDir:     "/opt/sql-audit-platform/platform",
		DataDir:        "/var/lib/sql-audit-platform/platform",
		HTTPAddr:       "127.0.0.1:8080",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: "/var/lib/sql-audit-platform/platform/agent-bin",
		AdvertiseAddr:  "https://testhost:9443",
	}
	unit := SystemdUnit(opts)
	for _, want := range []string{
		"Description=SQL Audit Platform Control Plane\n",
		"ExecStart=/opt/sql-audit-platform/platform/controld service --data-dir /var/lib/sql-audit-platform/platform --http-addr 127.0.0.1:8080 --grpc-addr 0.0.0.0:9443 --agent-binary-dir /var/lib/sql-audit-platform/platform/agent-bin --advertise-addr https://testhost:9443\n",
		"Restart=always\n",
		"WantedBy=multi-user.target\n",
	} {
		if !strings.Contains(unit, want) {
			t.Fatalf("unit missing %q:\n%s", want, unit)
		}
	}
	if got := ParseUnitExecStart(unit); !strings.HasPrefix(got, "/opt/sql-audit-platform/platform/controld service ") {
		t.Fatalf("ExecStart = %q", got)
	}

	spaced := opts
	spaced.InstallDir = "/opt/sql audit platform"
	spaced.DataDir = "/var/lib/sql audit platform"
	spaced.AgentBinaryDir = "/var/lib/sql audit platform/agent-bin"
	spacedUnit := SystemdUnit(spaced)
	if !strings.Contains(spacedUnit, `ExecStart="/opt/sql audit platform/controld" service --data-dir "/var/lib/sql audit platform"`) {
		t.Fatalf("spaced ExecStart not quoted:\n%s", spacedUnit)
	}
}

func TestDefaultDirectoryConstants(t *testing.T) {
	if WindowsDefaultInstallDir != `C:\Program Files\SQL Audit Platform\platform` {
		t.Fatalf("WindowsDefaultInstallDir = %q", WindowsDefaultInstallDir)
	}
	if WindowsDefaultDataDir != `C:\ProgramData\SQL Audit Platform\platform` {
		t.Fatalf("WindowsDefaultDataDir = %q", WindowsDefaultDataDir)
	}
	if UnixDefaultInstallDir != "/opt/sql-audit-platform/platform" {
		t.Fatalf("UnixDefaultInstallDir = %q", UnixDefaultInstallDir)
	}
	if UnixDefaultDataDir != "/var/lib/sql-audit-platform/platform" {
		t.Fatalf("UnixDefaultDataDir = %q", UnixDefaultDataDir)
	}
}

func TestOwnershipDecision(t *testing.T) {
	const winDir = `C:\Program Files\SQL Audit Platform\platform`
	const winLegacyDir = `C:\Program Files\SQL Audit Platform`
	const unixDir = "/opt/sql-audit-platform/platform"
	const unixLegacyDir = "/opt/sql-audit-platform"
	tests := []struct {
		name    string
		windows bool
		command string
		dir     string
		want    bool
	}{
		{"windows ours", true, `"C:\Program Files\SQL Audit Platform\platform\controld.exe" service --data-dir "C:\ProgramData\SQL Audit Platform\platform"`, winDir, true},
		{"windows legacy dir accepted for upgrade", true, `"C:\Program Files\SQL Audit Platform\controld.exe" service --data-dir "C:\ProgramData\SQL Audit Platform"`, winDir, true},
		{"windows legacy dir case insensitive and slash tolerant", true, `"c:/program files/sql audit platform/CONTROLD.EXE" service`, winDir, true},
		{"windows case insensitive and slash tolerant", true, `"c:/program files/sql audit platform/platform/CONTROLD.EXE" service`, winDir, true},
		{"windows trailing slash install dir", true, `"C:\Program Files\SQL Audit Platform\platform\controld.exe" service`, winDir + `\`, true},
		{"windows unquoted no-space path", true, `D:\ctl\controld.exe service`, `D:\ctl`, true},
		{"windows foreign exe", true, `"C:\Program Files\Other\other.exe" service`, winDir, false},
		{"windows different directory", true, `"D:\Other\controld.exe" service`, winDir, false},
		{"windows sibling directory", true, `"C:\Program Files\SQL Audit Platform\agent\controld.exe" service`, winDir, false},
		{"windows prefix trick", true, `"C:\Program Files\SQL Audit Platform\platform\controld.exe.evil" service`, winDir, false},
		{"windows legacy prefix trick", true, `"C:\Program Files\SQL Audit Platform\controld.exe.evil" service`, winDir, false},
		{"windows unclosed quote", true, `"C:\Program Files\SQL Audit Platform\platform\controld.exe service`, winDir, false},
		{"windows empty", true, "", winDir, false},
		{"windows legacy dir passed explicitly", true, `"C:\Program Files\SQL Audit Platform\controld.exe" service`, winLegacyDir, true},
		{"unix ours", false, "/opt/sql-audit-platform/platform/controld service --data-dir /var/lib/sql-audit-platform/platform", unixDir, true},
		{"unix legacy dir accepted for uninstall", false, "/opt/sql-audit-platform/controld service --data-dir /var/lib/sql-audit-platform", unixDir, true},
		{"unix trailing slash", false, "/opt/sql-audit-platform/platform/controld service", unixDir + "/", true},
		{"unix quoted path", false, `"/opt/sql audit/controld" service`, "/opt/sql audit", true},
		{"unix foreign binary", false, "/usr/bin/other --run", unixDir, false},
		{"unix different directory", false, "/srv/controld service", unixDir, false},
		{"unix sibling directory", false, "/opt/sql-audit-platform/agent/controld service", unixDir, false},
		{"unix prefix trick", false, "/opt/sql-audit-platform/platform/controld.evil service", unixDir, false},
		{"unix legacy prefix trick", false, "/opt/sql-audit-platform/controld.evil service", unixDir, false},
		{"unix empty", false, "", unixDir, false},
		{"unix legacy dir passed explicitly", false, "/opt/sql-audit-platform/controld service", unixLegacyDir, true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var got bool
			if tt.windows {
				got = OwnsWindowsCommand(tt.command, tt.dir)
			} else {
				got = OwnsUnixCommand(tt.command, tt.dir)
			}
			if got != tt.want {
				t.Fatalf("got %v want %v", got, tt.want)
			}
		})
	}
}

func TestStatusParsing(t *testing.T) {
	t.Run("sc query states", func(t *testing.T) {
		tests := []struct {
			name      string
			output    string
			installed bool
			running   bool
			state     string
		}{
			{"running", "SERVICE_NAME: SqlAuditPlatformControl\n        TYPE               : 10  WIN32_OWN_PROCESS\n        STATE              : 4  RUNNING\n", true, true, "running"},
			{"stopped", "SERVICE_NAME: SqlAuditPlatformControl\n        STATE              : 1  STOPPED\n", true, false, "stopped"},
			{"stop pending", "SERVICE_NAME: SqlAuditPlatformControl\n        STATE              : 3  STOP_PENDING\n", true, false, "stop_pending"},
			{"numeric fallback", "SERVICE_NAME: SqlAuditPlatformControl\n        ESTADO             : 4  EN EJECUCION\n", true, true, "running"},
			{"empty", "", false, false, "not installed"},
		}
		for _, tt := range tests {
			t.Run(tt.name, func(t *testing.T) {
				got := ParseSCQueryState(tt.output)
				if got.Installed != tt.installed || got.Running != tt.running || got.State != tt.state {
					t.Fatalf("got %+v", got)
				}
			})
		}
	})
	t.Run("systemctl is-active", func(t *testing.T) {
		tests := []struct {
			output  string
			state   string
			running bool
		}{
			{"active\n", "active", true},
			{"inactive\n", "inactive", false},
			{"failed\n", "failed", false},
			{"", "unknown", false},
		}
		for _, tt := range tests {
			state, running := ParseSystemctlActive(tt.output)
			if state != tt.state || running != tt.running {
				t.Fatalf("%q: got (%q,%v), want (%q,%v)", tt.output, state, running, tt.state, tt.running)
			}
		}
	})
	t.Run("http reachability", func(t *testing.T) {
		for _, status := range []int{200, 401} {
			if !HTTPStatusIsUp(status) {
				t.Fatalf("status %d should be up", status)
			}
		}
		for _, status := range []int{0, 204, 403, 404, 500} {
			if HTTPStatusIsUp(status) {
				t.Fatalf("status %d should not be up", status)
			}
		}
	})
}

func TestFirewallAndACLPlans(t *testing.T) {
	name, err := FirewallRuleName("0.0.0.0:9443")
	if err != nil || name != "SQL Audit Platform agents (gRPC 9443)" {
		t.Fatalf("rule name = %q err %v", name, err)
	}
	if _, err := FirewallRuleName("127.0.0.1"); err == nil {
		t.Fatal("expected invalid grpc address error")
	}
	add := FirewallAddArgs("9443")
	for _, want := range []string{"advfirewall", "firewall", "add", "rule", "name=SQL Audit Platform agents (gRPC 9443)", "dir=in", "action=allow", "protocol=TCP", "localport=9443"} {
		if !contains(add, want) {
			t.Fatalf("add args missing %q: %v", want, add)
		}
	}
	del := FirewallDeleteArgs("9443")
	for _, want := range []string{"advfirewall", "firewall", "delete", "rule", "name=SQL Audit Platform agents (gRPC 9443)"} {
		if !contains(del, want) {
			t.Fatalf("delete args missing %q: %v", want, del)
		}
	}
	acl := ICACLSArgs(`C:\ProgramData\SQL Audit Platform\platform\`)
	if acl[0] != `C:\ProgramData\SQL Audit Platform\platform` || acl[1] != "/inheritance:r" {
		t.Fatalf("acl args = %v", acl)
	}
	if got := strings.Join(acl, " "); !strings.Contains(got, "*S-1-5-18:(OI)(CI)F") || !strings.Contains(got, "*S-1-5-32-544:(OI)(CI)F") {
		t.Fatalf("acl grants missing: %v", acl)
	}
}

func TestParseFlagValue(t *testing.T) {
	cmd := `"C:\Program Files\SQL Audit Platform\platform\controld.exe" service --data-dir "C:\ProgramData\SQL Audit Platform\platform" --http-addr 127.0.0.1:8080 --grpc-addr 0.0.0.0:10443 --advertise-addr https://h:10443`
	if got := ParseFlagValue(cmd, "--grpc-addr"); got != "0.0.0.0:10443" {
		t.Fatalf("grpc = %q", got)
	}
	if got := ParseFlagValue(cmd, "--data-dir"); got != `C:\ProgramData\SQL Audit Platform\platform` {
		t.Fatalf("data dir = %q", got)
	}
	if got := ParseFlagValue(cmd, "--missing"); got != "" {
		t.Fatalf("missing = %q", got)
	}
}

func contains(list []string, want string) bool {
	for _, v := range list {
		if v == want {
			return true
		}
	}
	return false
}

func TestInstallServiceTLSFlags(t *testing.T) {
	opts, err := resolveInstallOptions([]string{
		"--http-addr", "0.0.0.0:8443",
		"--http-tls-cert", "/srv/ctl data/http.crt",
		"--http-tls-key", "/srv/ctl data/http.key",
		"--http-hosts", "SQL-Audit.Corp.Local:8443, ctl.example",
	}, "testhost", false)
	if err != nil {
		t.Fatalf("resolveInstallOptions: %v", err)
	}
	if opts.HTTPAddr != "0.0.0.0:8443" || opts.HTTPTLSCert != "/srv/ctl data/http.crt" ||
		opts.HTTPTLSKey != "/srv/ctl data/http.key" || opts.HTTPHosts != "sql-audit.corp.local,ctl.example" {
		t.Fatalf("unexpected options: %+v", opts)
	}
	unit := SystemdUnit(opts)
	if !strings.Contains(unit, `--http-tls-cert "/srv/ctl data/http.crt"`) {
		t.Fatalf("ExecStart missing quoted tls cert:\n%s", unit)
	}
	exec := ParseUnitExecStart(unit)
	for flag, want := range map[string]string{
		"--http-addr":     "0.0.0.0:8443",
		"--http-tls-cert": "/srv/ctl data/http.crt",
		"--http-tls-key":  "/srv/ctl data/http.key",
		"--http-hosts":    "sql-audit.corp.local,ctl.example",
	} {
		if got := ParseFlagValue(exec, flag); got != want {
			t.Fatalf("ExecStart %s = %q, want %q; command %q", flag, got, want, exec)
		}
	}
}

func TestWindowsBinPathIncludesHTTPTLSFlags(t *testing.T) {
	opts := InstallOptions{
		InstallDir:     `C:\Program Files\SQL Audit Platform\platform`,
		DataDir:        `C:\ProgramData\SQL Audit Platform\platform`,
		HTTPAddr:       "0.0.0.0:8443",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: `C:\ProgramData\SQL Audit Platform\platform\agent-bin`,
		AdvertiseAddr:  "https://ctl.example:9443",
		HTTPTLSCert:    `C:\ProgramData\SQL Audit Platform\platform\http.crt`,
		HTTPTLSKey:     `C:\ProgramData\SQL Audit Platform\platform\http.key`,
		HTTPHosts:      "sql-audit.corp.local,ctl.example",
	}
	bin := WindowsBinPath(opts)
	for flag, want := range map[string]string{
		"--http-tls-cert": opts.HTTPTLSCert,
		"--http-tls-key":  opts.HTTPTLSKey,
		"--http-hosts":    opts.HTTPHosts,
	} {
		if got := ParseFlagValue(bin, flag); got != want {
			t.Fatalf("binPath %s = %q, want %q; command %q", flag, got, want, bin)
		}
	}
}

func TestInstallServiceHTTPValidation(t *testing.T) {
	tests := []struct {
		name    string
		args    []string
		wantErr string
	}{
		{"non-loopback without tls", []string{"--http-addr", "0.0.0.0:8443"}, "refusing to serve the admin API in plaintext on a non-loopback address"},
		{"cert without key", []string{"--http-tls-cert", "http.crt"}, "http tls cert and key"},
		{"key without cert", []string{"--http-tls-key", "http.key"}, "http tls cert and key"},
		{"invalid hosts scheme", []string{"--http-hosts", "https://ctl.example"}, "must not include a scheme"},
		{"invalid hosts path", []string{"--http-hosts", "ctl.example/api"}, "must not include a path"},
		{"invalid hosts empty entry", []string{"--http-hosts", "ctl.example,"}, "must not be empty"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			_, err := resolveInstallOptions(tt.args, "testhost", false)
			if err == nil {
				t.Fatalf("expected error containing %q", tt.wantErr)
			}
			if !strings.Contains(err.Error(), tt.wantErr) {
				t.Fatalf("error = %v, want containing %q", err, tt.wantErr)
			}
		})
	}
}

func TestInstallServiceHelpListsHTTPTLSFlags(t *testing.T) {
	_, err := resolveInstallOptions([]string{"--help"}, "testhost", false)
	if !errors.Is(err, flag.ErrHelp) {
		t.Fatalf("expected help error, got %v", err)
	}
	for _, want := range []string{"http-tls-cert", "http-tls-key", "http-hosts"} {
		if !strings.Contains(err.Error(), want) {
			t.Fatalf("help missing %q: %v", want, err)
		}
	}
}
