// Package netguard vets administrator-configured outbound targets so the
// control plane cannot be used to reach loopback, private, link-local,
// multicast or unspecified addresses.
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

// ValidateHost rejects host when it is (or resolves to) a blocked address.
// Hostnames must resolve; resolution failures are refused.
func ValidateHost(ctx context.Context, host string) error {
	h, ip, err := staticHost(host)
	if err != nil || ip != nil {
		return err
	}
	addrs, err := lookupIPAddr(ctx, h)
	if err != nil {
		return fmt.Errorf("resolve %s: %w", h, err)
	}
	if len(addrs) == 0 {
		return fmt.Errorf("resolve %s: no addresses", h)
	}
	for _, a := range addrs {
		if Blocked(a.IP) {
			return fmt.Errorf("%w: %s resolves to %s", ErrForbiddenAddress, h, a.IP)
		}
	}
	return nil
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

// control rejects a connection attempt whose resolved peer address is blocked.
// It runs after DNS resolution and before the socket connects.
func control(_, address string, _ syscall.RawConn) error {
	host, _, err := net.SplitHostPort(address)
	if err != nil {
		return fmt.Errorf("%w: %s", ErrForbiddenAddress, address)
	}
	ip := parseIP(host)
	if ip == nil || Blocked(ip) {
		return fmt.Errorf("%w: %s", ErrForbiddenAddress, host)
	}
	return nil
}

// NewDialer returns a dialer that refuses blocked peer addresses after DNS
// resolution.
func NewDialer(timeout time.Duration) *net.Dialer {
	return &net.Dialer{Timeout: timeout, KeepAlive: 30 * time.Second, Control: control}
}

// DialContext dials through a guarded dialer.
func DialContext(ctx context.Context, network, addr string) (net.Conn, error) {
	return NewDialer(10*time.Second).DialContext(ctx, network, addr)
}
