package svc

import (
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
	"testing"
)

func linuxOpts() InstallOptions {
	return InstallOptions{
		InstallDir:     "/opt/sql-audit-platform/platform",
		DataDir:        "/var/lib/sql-audit-platform/platform",
		HTTPAddr:       "127.0.0.1:8080",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: "/var/lib/sql-audit-platform/platform/agent-bin",
		AdvertiseAddr:  "https://testhost:9443",
	}
}

func unitLines(unit string) map[string]bool {
	m := map[string]bool{}
	for _, l := range strings.Split(unit, "\n") {
		m[l] = true
	}
	return m
}

func TestSystemdUnitHardening(t *testing.T) {
	unit := SystemdUnit(linuxOpts())
	lines := unitLines(unit)
	for _, want := range []string{
		"User=sqlaudit",
		"Group=sqlaudit",
		"NoNewPrivileges=yes",
		"ProtectSystem=strict",
		"ProtectHome=yes",
		"PrivateTmp=yes",
		"ReadWritePaths=/var/lib/sql-audit-platform/platform",
	} {
		if !lines[want] {
			t.Errorf("unit missing line %q:\n%s", want, unit)
		}
	}
	if strings.Contains(unit, "AmbientCapabilities") {
		t.Errorf("capability granted for unprivileged ports:\n%s", unit)
	}
	if strings.Index(unit, "[Service]") > strings.Index(unit, "User=sqlaudit") ||
		strings.Index(unit, "User=sqlaudit") > strings.Index(unit, "[Install]") {
		t.Errorf("hardening keys outside [Service]:\n%s", unit)
	}
}

func TestSystemdUnitReadWritePaths(t *testing.T) {
	opts := linuxOpts()
	opts.AgentBinaryDir = "/srv/agent bins"
	got := ""
	for _, l := range strings.Split(SystemdUnit(opts), "\n") {
		if strings.HasPrefix(l, "ReadWritePaths=") {
			got = l
		}
	}
	want := `ReadWritePaths=/var/lib/sql-audit-platform/platform /srv/agent\x20bins`
	if got != want {
		t.Fatalf("got %q, want %q", got, want)
	}
	if paths := UnitReadWritePaths(linuxOpts()); !reflect.DeepEqual(paths, []string{"/var/lib/sql-audit-platform/platform"}) {
		t.Fatalf("agent dir under data dir must not be repeated: %v", paths)
	}
}

func TestSystemdUnitCapabilityOnlyForLowPorts(t *testing.T) {
	tests := []struct {
		name       string
		http, grpc string
		want       bool
	}{
		{"high ports", "127.0.0.1:8080", "0.0.0.0:9443", false},
		{"grpc 443", "127.0.0.1:8080", "0.0.0.0:443", true},
		{"http 80", "0.0.0.0:80", "0.0.0.0:9443", true},
		{"boundary 1024", "127.0.0.1:1024", "0.0.0.0:1024", false},
		{"boundary 1023", "127.0.0.1:1023", "0.0.0.0:9443", true},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			opts := linuxOpts()
			opts.HTTPAddr, opts.GRPCAddr = tc.http, tc.grpc
			got := unitLines(SystemdUnit(opts))["AmbientCapabilities=CAP_NET_BIND_SERVICE"]
			if got != tc.want {
				t.Fatalf("AmbientCapabilities present = %v, want %v", got, tc.want)
			}
		})
	}
}

func TestAccountCommands(t *testing.T) {
	tests := []struct {
		name                string
		userExists, grpExst bool
		want                [][]string
	}{
		{"both missing", false, false, [][]string{
			{"groupadd", "--system", "sqlaudit"},
			{"useradd", "--system", "--no-create-home", "--shell", "/usr/sbin/nologin", "--gid", "sqlaudit", "sqlaudit"},
		}},
		{"group exists", false, true, [][]string{
			{"useradd", "--system", "--no-create-home", "--shell", "/usr/sbin/nologin", "--gid", "sqlaudit", "sqlaudit"},
		}},
		{"both exist (idempotent re-run)", true, true, nil},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			got := AccountCommands(tc.userExists, tc.grpExst)
			if !reflect.DeepEqual(got, tc.want) {
				t.Fatalf("got %v, want %v", got, tc.want)
			}
		})
	}
}

func TestOwnedDirs(t *testing.T) {
	if got := OwnedDirs(linuxOpts()); !reflect.DeepEqual(got, []string{"/var/lib/sql-audit-platform/platform"}) {
		t.Fatalf("got %v", got)
	}
	opts := linuxOpts()
	opts.AgentBinaryDir = "/srv/agent-bin"
	want := []string{"/var/lib/sql-audit-platform/platform", "/srv/agent-bin"}
	if got := OwnedDirs(opts); !reflect.DeepEqual(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
}

func TestChownTreeKeepsDataAndIsIdempotent(t *testing.T) {
	root := t.TempDir()
	sub := filepath.Join(root, "agent-bin")
	if err := os.MkdirAll(sub, 0o700); err != nil {
		t.Fatal(err)
	}
	files := []string{filepath.Join(root, "controld.db"), filepath.Join(sub, "agent")}
	for _, f := range files {
		if err := os.WriteFile(f, []byte("data"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	var seen []string
	lchown := func(p string, uid, gid int) error {
		if uid != 42 || gid != 43 {
			t.Errorf("uid/gid = %d/%d", uid, gid)
		}
		seen = append(seen, p)
		return nil
	}
	for run := 0; run < 2; run++ {
		seen = nil
		if err := chownTree(root, 42, 43, lchown); err != nil {
			t.Fatal(err)
		}
		want := append([]string{root, sub}, files...)
		sort.Strings(want)
		sort.Strings(seen)
		if !reflect.DeepEqual(seen, want) {
			t.Fatalf("run %d chowned %v, want %v", run, seen, want)
		}
	}
	for _, f := range files {
		if b, err := os.ReadFile(f); err != nil || string(b) != "data" {
			t.Fatalf("data lost in %s: %v", f, err)
		}
	}
}
