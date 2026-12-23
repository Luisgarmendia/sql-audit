package svc

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/tls"
	"crypto/x509"
	"io/fs"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestPlanSelfSigned(t *testing.T) {
	plan := PlanSelfSigned("/var/lib/sql-audit-platform/platform", "audit01", "0.0.0.0:8443", "audit.example.com,10.0.0.5:8443,audit01")
	if plan.CertPath != "/var/lib/sql-audit-platform/platform/http-tls.crt" || plan.KeyPath != "/var/lib/sql-audit-platform/platform/http-tls.key" {
		t.Fatalf("paths = %q, %q", plan.CertPath, plan.KeyPath)
	}
	if plan.KeyMode != 0o600 || plan.CertMode != 0o644 {
		t.Fatalf("modes key=%o cert=%o, want 600 and 644", plan.KeyMode, plan.CertMode)
	}
	if plan.Owner != ServiceUser || plan.Group != ServiceGroup {
		t.Fatalf("owner = %s:%s, want %s:%s", plan.Owner, plan.Group, ServiceUser, ServiceGroup)
	}
	wantDNS := []string{"audit01", "localhost", "audit.example.com"}
	if !slices.Equal(plan.DNSNames, wantDNS) {
		t.Fatalf("DNSNames = %v, want %v", plan.DNSNames, wantDNS)
	}
	var ips []string
	for _, ip := range plan.IPs {
		ips = append(ips, ip.String())
	}
	wantIPs := []string{"127.0.0.1", "::1", "10.0.0.5"}
	if !slices.Equal(ips, wantIPs) {
		t.Fatalf("IPs = %v, want %v", ips, wantIPs)
	}

	t.Run("specific bind address is included", func(t *testing.T) {
		p := PlanSelfSigned("/d", "", "192.168.1.9:8443", "")
		if !slices.ContainsFunc(p.IPs, func(ip net.IP) bool { return ip.String() == "192.168.1.9" }) {
			t.Fatalf("IPs = %v, want 192.168.1.9", p.IPs)
		}
		if !slices.Equal(p.DNSNames, []string{"localhost"}) {
			t.Fatalf("DNSNames = %v", p.DNSNames)
		}
	})
}

func TestWriteSelfSigned(t *testing.T) {
	dir := t.TempDir()
	plan := PlanSelfSigned(filepath.ToSlash(dir), "audit01", "0.0.0.0:8443", "audit.example.com,10.0.0.5")
	plan.CertPath = filepath.Join(dir, "http-tls.crt")
	plan.KeyPath = filepath.Join(dir, "http-tls.key")
	now := time.Date(2026, 3, 1, 0, 0, 0, 0, time.UTC)

	if err := WriteSelfSigned(plan, now); err != nil {
		t.Fatalf("WriteSelfSigned: %v", err)
	}
	pair, err := tls.LoadX509KeyPair(plan.CertPath, plan.KeyPath)
	if err != nil {
		t.Fatalf("load pair: %v", err)
	}
	cert, err := x509.ParseCertificate(pair.Certificate[0])
	if err != nil {
		t.Fatal(err)
	}
	if err := cert.VerifyHostname("audit.example.com"); err != nil {
		t.Fatalf("dns san: %v", err)
	}
	if err := cert.VerifyHostname("10.0.0.5"); err != nil {
		t.Fatalf("ip san: %v", err)
	}
	for _, h := range []string{"localhost", "127.0.0.1", "::1"} {
		if err := cert.VerifyHostname(h); err != nil {
			t.Fatalf("san %s: %v", h, err)
		}
	}
	if pub, ok := cert.PublicKey.(*ecdsa.PublicKey); !ok || pub.Curve != elliptic.P256() {
		t.Fatalf("public key = %T, want ECDSA P-256", cert.PublicKey)
	}
	if got := cert.NotAfter.Sub(now); got != 365*24*time.Hour {
		t.Fatalf("validity after now = %v, want 365 days", got)
	}
	if !cert.NotBefore.Before(now) || cert.NotAfter.Sub(now) < 300*24*time.Hour {
		t.Fatalf("validity %v..%v", cert.NotBefore, cert.NotAfter)
	}
	if runtime.GOOS != "windows" {
		st, err := os.Stat(plan.KeyPath)
		if err != nil {
			t.Fatal(err)
		}
		if st.Mode().Perm() != fs.FileMode(0o600) {
			t.Fatalf("key mode = %o, want 600", st.Mode().Perm())
		}
	}

	t.Run("missing cert regenerates both files", func(t *testing.T) {
		oldKey, _ := os.ReadFile(plan.KeyPath)
		if err := os.Remove(plan.CertPath); err != nil {
			t.Fatal(err)
		}
		if err := WriteSelfSigned(plan, now); err != nil {
			t.Fatal(err)
		}
		newKey, _ := os.ReadFile(plan.KeyPath)
		if string(oldKey) == string(newKey) {
			t.Fatal("key was not regenerated")
		}
		if _, err := tls.LoadX509KeyPair(plan.CertPath, plan.KeyPath); err != nil {
			t.Fatalf("pair does not match: %v", err)
		}
	})
	t.Run("existing pair is kept", func(t *testing.T) {
		before, _ := os.ReadFile(plan.CertPath)
		if err := WriteSelfSigned(plan, now.Add(time.Hour)); err != nil {
			t.Fatal(err)
		}
		after, _ := os.ReadFile(plan.CertPath)
		if string(before) != string(after) {
			t.Fatal("certificate was regenerated")
		}
	})
}

func TestResolveInstallOptionsTLS(t *testing.T) {
	t.Run("tls flags reach the unit ExecStart", func(t *testing.T) {
		opts, err := resolveInstallOptions([]string{"--http-addr", "0.0.0.0:8443", "--http-tls-cert", "/etc/sa/c.pem", "--http-tls-key", "/etc/sa/k.pem"}, "h", false)
		if err != nil {
			t.Fatal(err)
		}
		exec := ParseUnitExecStart(SystemdUnit(opts))
		if ParseFlagValue(exec, "--http-addr") != "0.0.0.0:8443" ||
			ParseFlagValue(exec, "--http-tls-cert") != "/etc/sa/c.pem" ||
			ParseFlagValue(exec, "--http-tls-key") != "/etc/sa/k.pem" {
			t.Fatalf("ExecStart = %q", exec)
		}
	})
	t.Run("non-loopback without tls is refused", func(t *testing.T) {
		_, err := resolveInstallOptions([]string{"--http-addr", "0.0.0.0:8443"}, "h", false)
		if err == nil || !strings.Contains(err.Error(), "plaintext on a non-loopback") {
			t.Fatalf("err = %v", err)
		}
	})
	t.Run("self-signed points the unit at data dir files", func(t *testing.T) {
		opts, err := resolveInstallOptions([]string{"--http-addr", "0.0.0.0:8443", "--http-tls-self-signed", "--data-dir", "/srv/sa"}, "h", false)
		if err != nil {
			t.Fatal(err)
		}
		if !opts.HTTPTLSSelfSigned || opts.HTTPTLSCert != "/srv/sa/http-tls.crt" || opts.HTTPTLSKey != "/srv/sa/http-tls.key" {
			t.Fatalf("opts = %+v", opts)
		}
		exec := ParseUnitExecStart(SystemdUnit(opts))
		if ParseFlagValue(exec, "--http-tls-cert") != "/srv/sa/http-tls.crt" {
			t.Fatalf("ExecStart = %q", exec)
		}
	})
	t.Run("self-signed conflicts with explicit files", func(t *testing.T) {
		_, err := resolveInstallOptions([]string{"--http-addr", "0.0.0.0:8443", "--http-tls-self-signed", "--http-tls-cert", "/a", "--http-tls-key", "/b"}, "h", false)
		if err == nil || !strings.Contains(err.Error(), "cannot be combined") {
			t.Fatalf("err = %v", err)
		}
	})
	t.Run("self-signed is Linux only", func(t *testing.T) {
		_, err := resolveInstallOptions([]string{"--http-addr", "0.0.0.0:8443", "--http-tls-self-signed"}, "h", true)
		if err == nil || !strings.Contains(err.Error(), "Linux") {
			t.Fatalf("err = %v", err)
		}
	})
}

func TestServiceCanReadTLSFile(t *testing.T) {
	const svcUID, svcGID = 990, 990
	tests := []struct {
		name     string
		mode     fs.FileMode
		uid, gid int
		want     bool
	}{
		{"root 0600", 0o600, 0, 0, false},
		{"root 0644", 0o644, 0, 0, true},
		{"group sqlaudit 0640", 0o640, 0, svcGID, true},
		{"group other 0640", 0o640, 0, 1, false},
		{"owner sqlaudit 0600", 0o600, svcUID, 0, true},
		{"owner sqlaudit 0200", 0o200, svcUID, 0, false},
		{"owner other, group sqlaudit 0040", 0o040, 0, svcGID, true},
		{"owner sqlaudit 0040 group other", 0o040, svcUID, 0, false},
		{"owner and group sqlaudit 0040", 0o040, svcUID, svcGID, false},
		{"owner root, group sqlaudit 0640", 0o640, 0, svcGID, true},
		{"owner root, group other 0604", 0o604, 0, 1, true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := serviceCanRead(tt.mode, tt.uid, tt.gid, svcUID, svcGID); got != tt.want {
				t.Fatalf("got %v want %v", got, tt.want)
			}
		})
	}
}
