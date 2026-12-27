package auth

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"io"
	"net/url"
	"strings"
	"time"

	"github.com/go-ldap/ldap/v3"
	"github.com/sqlaudit/control-plane/internal/netguard"
)

const (
	ldapTimeout = 10 * time.Second
	// matchingRuleInChain is LDAP_MATCHING_RULE_IN_CHAIN: transitive group
	// membership, including nested groups.
	matchingRuleInChain = "1.2.840.113556.1.4.1941"
)

// ErrInsecureURL rejects plain ldap:// without StartTLS.
var ErrInsecureURL = errors.New("plain ldap:// requires start_tls; credentials would travel in clear")

// BuildUserFilter substitutes the escaped username into the filter template.
func BuildUserFilter(template, username string) string {
	return strings.ReplaceAll(template, "{username}", ldap.EscapeFilter(username))
}

// ValidateURL accepts ldaps:// URLs, and ldap:// only together with StartTLS.
func ValidateURL(raw string, startTLS bool) error {
	u, err := url.Parse(raw)
	if err != nil || u.Host == "" {
		return errors.New("url must be ldaps://host[:port] or ldap://host[:port] with start_tls")
	}
	switch strings.ToLower(u.Scheme) {
	case "ldaps":
	case "ldap":
		if !startTLS {
			return ErrInsecureURL
		}
	default:
		return errors.New("url must be ldaps://host[:port] or ldap://host[:port] with start_tls")
	}
	return netguard.ValidateStaticHostForService(u.Hostname())
}

// LDAP is the real Directory, speaking LDAP over LDAPS or StartTLS only.
type LDAP struct{}

// NewLDAP returns the production Directory.
func NewLDAP() *LDAP { return &LDAP{} }

func tlsConfig(cfg Config, host string) (*tls.Config, error) {
	tc := &tls.Config{ServerName: host, MinVersion: tls.VersionTLS12, InsecureSkipVerify: cfg.InsecureSkipVerify} //nolint:gosec // explicit operator opt-in
	if strings.TrimSpace(cfg.CAPEM) != "" {
		pool := x509.NewCertPool()
		if !pool.AppendCertsFromPEM([]byte(cfg.CAPEM)) {
			return nil, errors.New("ca_pem contains no valid certificate")
		}
		tc.RootCAs = pool
	}
	return tc, nil
}

func dial(cfg Config) (*ldap.Conn, error) {
	if err := ValidateURL(cfg.URL, cfg.StartTLS); err != nil {
		return nil, err
	}
	u, _ := url.Parse(cfg.URL)
	tc, err := tlsConfig(cfg, u.Hostname())
	if err != nil {
		return nil, &DirectoryError{Code: CodeTLS, Err: err}
	}
	opts := []ldap.DialOpt{ldap.DialWithDialer(netguard.NewDialerForService(ldapTimeout))}
	if strings.EqualFold(u.Scheme, "ldaps") {
		opts = append(opts, ldap.DialWithTLSConfig(tc))
	}
	conn, err := ldap.DialURL(cfg.URL, opts...)
	if err != nil {
		return nil, connectError(fmt.Errorf("connect to directory: %w", err))
	}
	conn.SetTimeout(ldapTimeout)
	if !strings.EqualFold(u.Scheme, "ldaps") {
		if err := conn.StartTLS(tc); err != nil {
			_ = conn.Close()
			return nil, starttlsError(fmt.Errorf("start tls: %w", err))
		}
	}
	return conn, nil
}

func serviceBind(conn *ldap.Conn, cfg Config) error {
	if cfg.BindDN == "" {
		return nil
	}
	if err := conn.Bind(cfg.BindDN, cfg.BindPassword); err != nil {
		return &DirectoryError{Code: CodeBindFailed, Err: fmt.Errorf("service bind: %w", err)}
	}
	return nil
}

// Authenticate implements Directory. Cancelling ctx closes the connection so
// in-flight directory calls abort promptly.
func (l LDAP) Authenticate(ctx context.Context, cfg Config, username, password string) (User, error) {
	u, err := l.authenticate(ctx, cfg, username, password)
	if err != nil && ctx.Err() != nil {
		return User{}, ctx.Err()
	}
	return u, err
}

// watchContext closes cl when ctx is done; call the returned stop when finished.
func watchContext(ctx context.Context, cl io.Closer) (stop func()) {
	done, exited := make(chan struct{}), make(chan struct{})
	go func() {
		defer close(exited)
		select {
		case <-ctx.Done():
			_ = cl.Close()
		case <-done:
		}
	}()
	return func() { close(done); <-exited }
}

// searchError maps a user-search failure: a size-limit overflow means the
// filter matched several entries: an *AmbiguousUserError that also matches
// ErrInvalidCredentials (so the throttle counts it) while callers can still
// tell it apart; anything else is an infrastructure error.
func searchError(err error) error {
	var le *ldap.Error
	if errors.As(err, &le) && le.ResultCode == ldap.LDAPResultSizeLimitExceeded {
		return &AmbiguousUserError{}
	}
	return fmt.Errorf("search user: %w", err)
}

func (LDAP) authenticate(ctx context.Context, cfg Config, username, password string) (User, error) {
	// An empty password would turn the user bind into an anonymous (always
	// successful) bind, so reject it before touching the network.
	if password == "" {
		return User{}, ErrInvalidCredentials
	}
	name := NormalizeUsername(username)
	if name == "" {
		return User{}, ErrInvalidCredentials
	}
	if err := ctx.Err(); err != nil {
		return User{}, err
	}
	conn, err := dial(cfg)
	if err != nil {
		return User{}, err
	}
	defer conn.Close()
	defer watchContext(ctx, conn)()
	if err := serviceBind(conn, cfg); err != nil {
		return User{}, err
	}
	res, err := conn.Search(ldap.NewSearchRequest(cfg.BaseDN, ldap.ScopeWholeSubtree, ldap.NeverDerefAliases, 2,
		int(ldapTimeout/time.Second), false, BuildUserFilter(cfg.UserFilter, name),
		[]string{"displayName", "cn", "sAMAccountName"}, nil))
	if err != nil {
		return User{}, searchError(err)
	}
	if len(res.Entries) > 1 {
		return User{}, &AmbiguousUserError{Matches: len(res.Entries)}
	}
	if len(res.Entries) == 0 {
		return User{}, ErrInvalidCredentials
	}
	entry := res.Entries[0]
	if err := conn.Bind(entry.DN, password); err != nil {
		var le *ldap.Error
		if errors.As(err, &le) && le.ResultCode == ldap.LDAPResultInvalidCredentials {
			return User{}, ErrInvalidCredentials
		}
		return User{}, fmt.Errorf("user bind: %w", err)
	}
	// Re-bind as the service account: the user may not be allowed to read
	// group membership.
	if err := serviceBind(conn, cfg); err != nil {
		return User{}, err
	}
	role := ""
	for _, g := range []struct{ dn, role string }{{cfg.AdminGroupDN, RoleAdmin}, {cfg.ViewerGroupDN, RoleViewer}} {
		if g.dn == "" {
			continue
		}
		member, err := inGroup(conn, entry.DN, g.dn)
		if err != nil {
			return User{}, err
		}
		if member {
			role = g.role
			break
		}
	}
	if role == "" {
		return User{}, ErrNotInGroup
	}
	user := User{Username: name, DisplayName: entry.GetAttributeValue("displayName"), Role: role}
	if v := entry.GetAttributeValue("sAMAccountName"); v != "" {
		user.Username = v
	}
	if user.DisplayName == "" {
		user.DisplayName = entry.GetAttributeValue("cn")
	}
	if user.DisplayName == "" {
		user.DisplayName = user.Username
	}
	return user, nil
}

// inGroup reports transitive membership by testing the user entry itself with
// the in-chain matching rule.
func inGroup(conn *ldap.Conn, userDN, groupDN string) (bool, error) {
	filter := fmt.Sprintf("(memberOf:%s:=%s)", matchingRuleInChain, ldap.EscapeFilter(groupDN))
	res, err := conn.Search(ldap.NewSearchRequest(userDN, ldap.ScopeBaseObject, ldap.NeverDerefAliases, 1,
		int(ldapTimeout/time.Second), false, filter, []string{"dn"}, nil))
	if err != nil {
		return false, fmt.Errorf("check group membership: %w", err)
	}
	return len(res.Entries) > 0, nil
}
