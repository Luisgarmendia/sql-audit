package auth

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"crypto/x509/pkix"
	"errors"
	"fmt"
	"math/big"
	"net"
	"reflect"
	"testing"
	"time"

	"github.com/go-ldap/ldap/v3"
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

func testCert(t *testing.T, cn string, dns ...string) *x509.Certificate {
	t.Helper()
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	tpl := &x509.Certificate{
		SerialNumber: big.NewInt(1), Subject: pkix.Name{CommonName: cn}, DNSNames: dns,
		NotBefore: time.Unix(0, 0), NotAfter: time.Unix(1<<31, 0),
	}
	der, err := x509.CreateCertificate(rand.Reader, tpl, tpl, &key.PublicKey, key)
	if err != nil {
		t.Fatal(err)
	}
	c, err := x509.ParseCertificate(der)
	if err != nil {
		t.Fatal(err)
	}
	return c
}

func TestHostnameMismatchCarriesCertHosts(t *testing.T) {
	many := []string{"a.x", "b.x", "a.x", "c.x", "d.x", "e.x", "f.x", "g.x"}
	for _, tc := range []struct {
		name string
		cert *x509.Certificate
		want []string
	}{
		{"san", testCert(t, "ignored", "zamo-dc-01.zamorano.edu"), []string{"zamo-dc-01.zamorano.edu"}},
		{"dedup and cap", testCert(t, "cn", many...), []string{"a.x", "b.x", "c.x", "d.x", "e.x"}},
		{"cn fallback", testCert(t, "dc.example.com"), []string{"dc.example.com"}},
	} {
		herr := x509.HostnameError{Certificate: tc.cert, Host: "zamorano.edu"}
		wrapped := map[string]error{
			"ldaps dial": connectError(fmt.Errorf("connect to directory: %w",
				ldap.NewError(ldap.ErrorNetwork, &tls.CertificateVerificationError{Err: herr}))),
			"starttls": starttlsError(fmt.Errorf("start tls: %w",
				ldap.NewError(ldap.ErrorNetwork, &tls.CertificateVerificationError{Err: herr}))),
		}
		for name, err := range wrapped {
			t.Run(tc.name+"/"+name, func(t *testing.T) {
				if got := ErrorCode(err); got != CodeTLS {
					t.Fatalf("code = %q, want tls", got)
				}
				if got := CertHosts(err); !reflect.DeepEqual(got, tc.want) {
					t.Fatalf("CertHosts = %v, want %v", got, tc.want)
				}
			})
		}
	}
}

func TestCertHostsAbsentForOtherErrors(t *testing.T) {
	for name, err := range map[string]error{
		"unknown authority": connectError(fmt.Errorf("connect: %w", x509.UnknownAuthorityError{})),
		"unreachable":       connectError(&net.OpError{Op: "dial", Err: errors.New("refused")}),
		"plain":             errors.New("boom"),
	} {
		if got := CertHosts(err); got != nil {
			t.Errorf("%s: CertHosts = %v, want nil", name, got)
		}
	}
}
