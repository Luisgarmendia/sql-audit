package auth

import (
	"strings"
	"testing"
)

func TestValidateURLRejectsInternalHosts(t *testing.T) {
	for _, ok := range []string{
		"ldaps://dc.example.com:636",
		"ldap://dc.example.com:389",
		"ldaps://93.184.216.34:636",
	} {
		if err := ValidateURL(ok, true); err != nil {
			t.Errorf("public directory URL %q rejected: %v", ok, err)
		}
	}
	for _, bad := range []string{
		"ldaps://127.0.0.1:636",
		"ldaps://10.0.0.1:636",
		"ldaps://172.16.0.1:636",
		"ldaps://192.168.1.1:636",
		"ldaps://[::1]:636",
		"ldaps://[fc00::1]:636",
		"ldaps://169.254.169.254:636",
		"ldaps://[fe80::1]:636",
		"ldaps://224.0.0.1:636",
		"ldaps://0.0.0.0:636",
		"ldaps://[::]:636",
		"ldaps://localhost:636",
	} {
		err := ValidateURL(bad, true)
		if err == nil || !strings.Contains(err.Error(), "not allowed") {
			t.Errorf("internal directory URL %q = %v, want not allowed", bad, err)
		}
	}
}

func TestLDAPDialRefusesInternalTarget(t *testing.T) {
	_, err := dial(Config{URL: "ldaps://127.0.0.1:1"})
	if err == nil || !strings.Contains(err.Error(), "not allowed") {
		t.Fatalf("dial internal directory = %v, want a not-allowed refusal", err)
	}
}
