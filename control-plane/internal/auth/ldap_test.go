package auth

import (
	"net"
	"strings"
	"testing"
	"time"
)

func TestValidateURLServiceTargets(t *testing.T) {
	for _, ok := range []string{
		"ldaps://dc.example.com:636",
		"ldap://dc.example.com:389",
		"ldaps://93.184.216.34:636",
		"ldaps://127.0.0.1:636",
		"ldaps://10.0.0.1:636",
		"ldaps://172.16.0.1:636",
		"ldaps://192.168.1.1:636",
		"ldaps://[::1]:636",
		"ldaps://[fc00::1]:636",
		"ldaps://localhost:636",
	} {
		if err := ValidateURL(ok, true); err != nil {
			t.Errorf("directory URL %q rejected: %v", ok, err)
		}
	}
	for _, bad := range []string{
		"ldaps://169.254.169.254:636",
		"ldaps://[fe80::1]:636",
		"ldaps://224.0.0.1:636",
		"ldaps://[ff02::1]:636",
		"ldaps://0.0.0.0:636",
		"ldaps://[::]:636",
	} {
		err := ValidateURL(bad, true)
		if err == nil || !strings.Contains(err.Error(), "not allowed") {
			t.Errorf("blocked directory URL %q = %v, want not allowed", bad, err)
		}
	}
}

func TestLDAPDialAllowsLoopbackTarget(t *testing.T) {
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer lis.Close()
	accepted := make(chan struct{})
	go func() {
		c, err := lis.Accept()
		if err == nil {
			close(accepted)
			_ = c.Close()
		}
	}()
	_, err = dial(Config{URL: "ldaps://" + lis.Addr().String()})
	if err == nil {
		t.Fatal("dial to closed TLS fixture succeeded")
	}
	if strings.Contains(err.Error(), "not allowed") {
		t.Fatalf("loopback directory was forbidden: %v", err)
	}
	select {
	case <-accepted:
	case <-time.After(2 * time.Second):
		t.Fatal("loopback directory was never dialed")
	}
}

func TestLDAPDialRejectsLinkLocalTarget(t *testing.T) {
	_, err := dial(Config{URL: "ldaps://169.254.169.254:636"})
	if err == nil || !strings.Contains(err.Error(), "not allowed") {
		t.Fatalf("dial link-local directory = %v, want a not-allowed refusal", err)
	}
}
