// Package netguard vets administrator-configured outbound targets.
//
// The strict helpers (Blocked, ValidateStaticHost, ValidateHost, ValidateURL,
// NewClient and NewDialer) keep public notification channels (webhooks, Slack
// and Teams) from reaching loopback, private RFC1918/ULA, link-local,
// multicast or unspecified addresses. The *ForService helpers allow loopback
// and private RFC1918/ULA targets for administrator-configured internal
// services (LDAP/AD directories and SMTP relays) while still rejecting nil,
// unspecified, link-local (169.254.0.0/16, fe80::/10 and metadata) and
// multicast addresses.
package netguard

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"strings"
	"syscall"
	"time"
)

// ErrForbiddenAddress marks a target whose host or resolved address is not a
// permitted public unicast address.
var ErrForbiddenAddress = errors.New("target address is not allowed")

// lookupIPAddr is a variable so package tests can resolve deterministic
// hostnames without touching DNS.
var lookupIPAddr = net.DefaultResolver.LookupIPAddr

// Blocked reports whether ip is loopback, private (RFC1918 or IPv6 ULA),
// link-local, multicast or unspecified.
func Blocked(ip net.IP) bool {
	if ip == nil {
		return true
	}
	if v4 := ip.To4(); v4 != nil {
		ip = v4
	}
	return ip.IsLoopback() || ip.IsPrivate() || ip.IsLinkLocalUnicast() ||
		ip.IsLinkLocalMulticast() || ip.IsMulticast() || ip.IsUnspecified()
}

// BlockedForService reports whether ip is forbidden as the target of an
// administrator-configured internal service such as LDAP/AD or SMTP. Loopback
// and private RFC1918/ULA addresses are allowed; nil, unspecified, link-local
// unicast/multicast and multicast addresses are blocked.
func BlockedForService(ip net.IP) bool {
	if ip == nil {
		return true
	}
	if v4 := ip.To4(); v4 != nil {
		ip = v4
	}
	return ip.IsLinkLocalUnicast() || ip.IsLinkLocalMulticast() ||
		ip.IsMulticast() || ip.IsUnspecified()
}

func normalizeHost(host string) string {
	h := strings.TrimSpace(host)
	if len(h) >= 2 && h[0] == '[' && h[len(h)-1] == ']' {
		h = h[1 : len(h)-1]
	}
	h = strings.TrimSuffix(h, ".")
	return strings.ToLower(h)
}

func parseIP(host string) net.IP {
	if i := strings.LastIndexByte(host, '%'); i >= 0 {
		host = host[:i]
	}
	return net.ParseIP(host)
}

func staticHost(host string) (string, net.IP, error) {
	h := normalizeHost(host)
	if h == "" {
		return "", nil, errors.New("target host is empty")
	}
	if ip := parseIP(h); ip != nil {
		if Blocked(ip) {
			return "", nil, fmt.Errorf("%w: %s", ErrForbiddenAddress, h)
		}
		return h, ip, nil
	}
	if h == "localhost" || strings.HasSuffix(h, ".localhost") {
		return "", nil, fmt.Errorf("%w: %s", ErrForbiddenAddress, h)
	}
	return h, nil, nil
}

// ValidateStaticHost rejects internal bare IP literals and localhost names
// without doing DNS I/O. It is the cheap save-time check; ValidateHost adds
// DNS resolution for delivery paths.
func ValidateStaticHost(host string) error {
	_, _, err := staticHost(host)
	return err
}

func localhostName(host string) bool {
	return host == "localhost" || strings.HasSuffix(host, ".localhost")
}

func staticHostForService(host string) (string, net.IP, error) {
	h := normalizeHost(host)
	if h == "" {
		return "", nil, errors.New("target host is empty")
	}
	if ip := parseIP(h); ip != nil {
		if BlockedForService(ip) {
			return "", nil, fmt.Errorf("%w: %s", ErrForbiddenAddress, h)
		}
		return h, ip, nil
	}
	return h, nil, nil
}

// ValidateStaticHostForService is the save-time check for administrator-
// configured internal services (LDAP/AD and SMTP). It allows loopback and
// private RFC1918/ULA literals (and localhost names) without DNS I/O while
// refusing link-local, multicast and unspecified addresses.
func ValidateStaticHostForService(host string) error {
	_, _, err := staticHostForService(host)
	return err
}

func resolveAndCheck(ctx context.Context, host string, blocked func(net.IP) bool) error {
	addrs, err := lookupIPAddr(ctx, host)
	if err != nil {
		return fmt.Errorf("resolve %s: %w", host, err)
	}
	if len(addrs) == 0 {
		return fmt.Errorf("resolve %s: no addresses", host)
	}
	for _, a := range addrs {
		if blocked(a.IP) {
			return fmt.Errorf("%w: %s resolves to %s", ErrForbiddenAddress, host, a.IP)
		}
	}
	return nil
}

// ValidateHost rejects host when it is (or resolves to) a blocked address.
// Hostnames must resolve; resolution failures are refused.
func ValidateHost(ctx context.Context, host string) error {
	h, ip, err := staticHost(host)
	if err != nil || ip != nil {
		return err
	}
	return resolveAndCheck(ctx, h, Blocked)
}

// ValidateHostForService resolves an internal service host (LDAP/AD or SMTP)
// and rejects it only when it is or resolves to a link-local, multicast or
// unspecified address. Loopback and private RFC1918/ULA addresses are allowed;
// resolution failures are refused.
func ValidateHostForService(ctx context.Context, host string) error {
	h, ip, err := staticHostForService(host)
	if err != nil || ip != nil {
		return err
	}
	if localhostName(h) {
		return nil
	}
	return resolveAndCheck(ctx, h, BlockedForService)
}

func validateURL(u *url.URL) error {
	if u == nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return errors.New("target must be an http or https URL")
	}
	return ValidateStaticHost(u.Hostname())
}

// ValidateURL reports whether raw is an http or https URL with a host that is
// not a blocked literal address or localhost name.
func ValidateURL(raw string) error {
	u, err := url.Parse(raw)
	if err != nil {
		return errors.New("target must be an http or https URL")
	}
	return validateURL(u)
}

// CheckRedirect re-validates every redirect target, including DNS resolution,
// and keeps the standard ten-redirect cap.
func CheckRedirect(req *http.Request, via []*http.Request) error {
	if len(via) >= 10 {
		return errors.New("stopped after 10 redirects")
	}
	if req == nil || req.URL == nil {
		return errors.New("redirect has no target URL")
	}
	if err := validateURL(req.URL); err != nil {
		return err
	}
	return ValidateHost(req.Context(), req.URL.Hostname())
}

// NewClient returns an HTTP client whose transport dials through the guarded
// dialer and whose redirect policy re-validates every hop.
func NewClient(timeout time.Duration) *http.Client {
	tr := http.DefaultTransport.(*http.Transport).Clone()
	// Dial the target directly so the guarded dialer sees the address that is
	// actually contacted instead of a proxy.
	tr.Proxy = nil
	tr.DialContext = DialContext
	return &http.Client{Timeout: timeout, Transport: tr, CheckRedirect: CheckRedirect}
}

func controlWith(address string, blocked func(net.IP) bool) error {
	host, _, err := net.SplitHostPort(address)
	if err != nil {
		return fmt.Errorf("%w: %s", ErrForbiddenAddress, address)
	}
	ip := parseIP(host)
	if ip == nil || blocked(ip) {
		return fmt.Errorf("%w: %s", ErrForbiddenAddress, host)
	}
	return nil
}

// control rejects a connection attempt whose resolved peer address is blocked.
// It runs after DNS resolution and before the socket connects.
func control(_, address string, _ syscall.RawConn) error {
	return controlWith(address, Blocked)
}

func controlForService(_, address string, _ syscall.RawConn) error {
	return controlWith(address, BlockedForService)
}

// NewDialer returns a dialer that refuses blocked peer addresses after DNS
// resolution.
func NewDialer(timeout time.Duration) *net.Dialer {
	return &net.Dialer{Timeout: timeout, KeepAlive: 30 * time.Second, Control: control}
}

// NewDialerForService returns a dialer for administrator-configured internal
// services (LDAP/AD and SMTP). It allows loopback and private RFC1918/ULA peer
// addresses after DNS resolution while refusing link-local, multicast and
// unspecified peers. Callers must still validate literal wildcard hosts through
// the *ForService validators because some platforms normalize a dial to 0.0.0.0
// or :: into loopback before the control hook runs.
func NewDialerForService(timeout time.Duration) *net.Dialer {
	return &net.Dialer{Timeout: timeout, KeepAlive: 30 * time.Second, Control: controlForService}
}

// DialContext dials through a guarded dialer.
func DialContext(ctx context.Context, network, addr string) (net.Conn, error) {
	return NewDialer(10*time.Second).DialContext(ctx, network, addr)
}
