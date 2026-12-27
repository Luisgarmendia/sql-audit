package api

import (
	"context"

	"github.com/sqlaudit/control-plane/internal/netguard"
)

// SetSMTPTargetCheckForTest replaces the SMTP outbound-target guard for the
// duration of a test and returns the restore function. This file is compiled
// only into test binaries, so production builds always keep the guard.
func init() {
	// Existing API tests use loopback SMTP fixtures; they exercise behaviour
	// other than the SSRF guard, while the guard tests explicitly install the
	// production check through SetSMTPTargetCheckForTest(nil).
	smtpTargetCheck = func(context.Context, string) error { return nil }
	ldapTargetCheck = func(context.Context, string) error { return nil }
}

// SetLDAPTargetCheckForTest replaces the LDAP save-time target guard for the
// duration of a test. Passing nil installs the production guard.
func SetLDAPTargetCheckForTest(check func(context.Context, string) error) (restore func()) {
	old := ldapTargetCheck
	if check == nil {
		check = netguard.ValidateHostForService
	}
	ldapTargetCheck = check
	return func() { ldapTargetCheck = old }
}

func SetSMTPTargetCheckForTest(check func(context.Context, string) error) (restore func()) {
	old := smtpTargetCheck
	if check == nil {
		check = netguard.ValidateHostForService
	}
	smtpTargetCheck = check
	return func() { smtpTargetCheck = old }
}
