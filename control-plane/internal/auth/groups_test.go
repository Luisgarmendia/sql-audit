package auth

import (
	"crypto/x509"
	"errors"
	"fmt"
	"net"
	"testing"
)

func TestBuildGroupFilterEscapesQuery(t *testing.T) {
	for _, tc := range []struct{ name, query, want string }{
		{"plain", "admins", "(&(objectClass=group)(cn=*admins*))"},
		{"star", "adm*", "(&(objectClass=group)(cn=*adm\\2a*))"},
		{"parens", "a(b)", "(&(objectClass=group)(cn=*a\\28b\\29*))"},
		{"backslash", "a\\b", "(&(objectClass=group)(cn=*a\\5cb*))"},
		{"nul", "a\x00b", "(&(objectClass=group)(cn=*a\\00b*))"},
		{"non-ascii", "ñ", "(&(objectClass=group)(cn=*\\c3\\b1*))"},
		{"invalid utf8", "\xff", "(&(objectClass=group)(cn=*\\ff*))"},
		{"injection", "x)(objectClass=*", "(&(objectClass=group)(cn=*x\\29\\28objectClass=\\2a*))"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := BuildGroupFilter(tc.query); got != tc.want {
				t.Fatalf("BuildGroupFilter(%q) = %q, want %q", tc.query, got, tc.want)
			}
		})
	}
}

func TestErrorCode(t *testing.T) {
	for _, tc := range []struct {
		name string
		err  error
		want string
	}{
		{"unreachable", &DirectoryError{Code: CodeUnreachable, Err: errors.New("x")}, "unreachable"},
		{"wrapped tls", fmt.Errorf("ctx: %w", &DirectoryError{Code: CodeTLS, Err: errors.New("x")}), "tls"},
		{"bind", &DirectoryError{Code: CodeBindFailed, Err: errors.New("x")}, "bind_failed"},
		{"unclassified", errors.New("boom"), CodeDirectoryError},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := ErrorCode(tc.err); got != tc.want {
				t.Fatalf("ErrorCode = %q, want %q", got, tc.want)
			}
		})
	}
	inner := errors.New("connect to directory: refused")
	if got := (&DirectoryError{Code: CodeUnreachable, Err: inner}).Error(); got != inner.Error() {
		t.Fatalf("message changed: %q", got)
	}
}

func TestConnectErrorClassification(t *testing.T) {
	tlsErr := x509.UnknownAuthorityError{}
	netErr := &net.OpError{Op: "dial", Err: errors.New("refused")}
	if got := ErrorCode(connectError(fmt.Errorf("connect to directory: %w", tlsErr))); got != CodeTLS {
		t.Fatalf("certificate error = %q, want tls", got)
	}
	if got := ErrorCode(connectError(fmt.Errorf("connect to directory: %w", netErr))); got != CodeUnreachable {
		t.Fatalf("network error = %q, want unreachable", got)
	}
}
