package auth

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/go-ldap/ldap/v3"
)

// Stable machine codes for directory infrastructure failures. Clients map them
// to guidance; the human message stays the error text.
const (
	CodeUnreachable    = "unreachable"
	CodeTLS            = "tls"
	CodeBindFailed     = "bind_failed"
	CodeDirectoryError = "directory_error" // any other directory failure
)

// Group is a directory group the operator can pick: its common name and DN.
type Group struct {
	Name string `json:"name"`
	DN   string `json:"dn"`
}

// GroupSearcher finds directory groups by part of their name, using the
// service account in cfg. Implementations return at most limit groups.
type GroupSearcher interface {
	SearchGroups(ctx context.Context, cfg Config, query string, limit int) ([]Group, error)
}

// DirectoryError tags an infrastructure failure with a stable Code while
// keeping the wrapped error's text unchanged.
type DirectoryError struct {
	Code string
	Err  error
	// CertHosts lists the host names the server certificate is valid for when
	// the failure is a TLS hostname mismatch; empty otherwise.
	CertHosts []string
}

func (e *DirectoryError) Error() string { return e.Err.Error() }
func (e *DirectoryError) Unwrap() error { return e.Err }

// ErrorCode returns the machine code of an infrastructure error, or
// CodeDirectoryError when it carries none.
func ErrorCode(err error) string {
	var de *DirectoryError
	if errors.As(err, &de) && de.Code != "" {
		return de.Code
	}
	return CodeDirectoryError
}

// maxCertHosts caps how many certificate names an error reports.
const maxCertHosts = 5

// CertHosts returns the certificate host names carried by a TLS hostname
// mismatch error, or nil for any other error.
func CertHosts(err error) []string {
	var de *DirectoryError
	if errors.As(err, &de) {
		return de.CertHosts
	}
	return nil
}

// certHosts returns the DNS names of the certificate in a hostname mismatch
// (deduplicated, at most maxCertHosts), falling back to the subject CN when it
// has no SAN DNS names.
func certHosts(err error) []string {
	var hostname x509.HostnameError
	if !errors.As(err, &hostname) || hostname.Certificate == nil {
		return nil
	}
	names := hostname.Certificate.DNSNames
	if len(names) == 0 && hostname.Certificate.Subject.CommonName != "" {
		names = []string{hostname.Certificate.Subject.CommonName}
	}
	var out []string
	seen := map[string]bool{}
	for _, n := range names {
		if n == "" || seen[n] {
			continue
		}
		seen[n] = true
		out = append(out, n)
		if len(out) == maxCertHosts {
			break
		}
	}
	return out
}

// starttlsError tags a StartTLS failure as a TLS problem.
func starttlsError(err error) error {
	return &DirectoryError{Code: CodeTLS, Err: err, CertHosts: certHosts(err)}
}

// connectError tags a dial failure as a certificate/TLS problem or as an
// unreachable server.
func connectError(err error) error {
	var (
		unknown  x509.UnknownAuthorityError
		hostname x509.HostnameError
		invalid  x509.CertificateInvalidError
		verify   *tls.CertificateVerificationError
		record   tls.RecordHeaderError
	)
	if errors.As(err, &unknown) || errors.As(err, &hostname) || errors.As(err, &invalid) ||
		errors.As(err, &verify) || errors.As(err, &record) {
		return &DirectoryError{Code: CodeTLS, Err: err, CertHosts: certHosts(err)}
	}
	return &DirectoryError{Code: CodeUnreachable, Err: err}
}

// BuildGroupFilter matches groups whose cn contains query, escaped per RFC 4515.
func BuildGroupFilter(query string) string {
	return "(&(objectClass=group)(cn=*" + ldap.EscapeFilter(query) + "*))"
}

// SearchGroups implements GroupSearcher with the same TLS settings, timeouts
// and service-account bind as login.
func (LDAP) SearchGroups(ctx context.Context, cfg Config, query string, limit int) ([]Group, error) {
	groups, err := searchGroups(ctx, cfg, query, limit)
	if err != nil && ctx.Err() != nil {
		return nil, ctx.Err()
	}
	return groups, err
}

func searchGroups(ctx context.Context, cfg Config, query string, limit int) ([]Group, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	conn, err := dial(cfg)
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	defer watchContext(ctx, conn)()
	if err := serviceBind(conn, cfg); err != nil {
		return nil, err
	}
	res, err := conn.Search(ldap.NewSearchRequest(cfg.BaseDN, ldap.ScopeWholeSubtree, ldap.NeverDerefAliases, limit,
		int(ldapTimeout/time.Second), false, BuildGroupFilter(query), []string{"cn"}, nil))
	if err != nil {
		var le *ldap.Error
		// A size-limit overflow still returns the first limit entries.
		if !(errors.As(err, &le) && le.ResultCode == ldap.LDAPResultSizeLimitExceeded && res != nil) {
			return nil, fmt.Errorf("search groups: %w", err)
		}
	}
	groups := make([]Group, 0, len(res.Entries))
	for _, e := range res.Entries {
		name := e.GetAttributeValue("cn")
		if name == "" {
			name = strings.TrimPrefix(strings.SplitN(e.DN, ",", 2)[0], "CN=")
		}
		groups = append(groups, Group{Name: name, DN: e.DN})
	}
	sort.Slice(groups, func(i, j int) bool { return strings.ToLower(groups[i].Name) < strings.ToLower(groups[j].Name) })
	return groups, nil
}
