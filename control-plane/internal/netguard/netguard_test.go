package netguard

import (
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"strings"
	"testing"
	"time"
)

func TestBlockedCategories(t *testing.T) {
	for _, tc := range []struct {
		ip   string
		want bool
	}{
		{"127.0.0.1", true},
		{"127.255.255.254", true},
		{"::1", true},
		{"10.0.0.1", true},
		{"172.16.0.1", true},
		{"172.31.255.255", true},
		{"192.168.1.1", true},
		{"fc00::1", true},
		{"fd12:3456::1", true},
		{"169.254.169.254", true},
		{"fe80::1", true},
		{"224.0.0.1", true},
		{"ff02::1", true},
		{"0.0.0.0", true},
		{"::", true},
		{"93.184.216.34", false},
		{"8.8.8.8", false},
		{"2606:4700:4700::1111", false},
	} {
		if got := Blocked(net.ParseIP(tc.ip)); got != tc.want {
			t.Errorf("Blocked(%s) = %v, want %v", tc.ip, got, tc.want)
		}
	}
	if !Blocked(nil) {
		t.Fatal("Blocked(nil) = false, want true")
	}
}

func TestBlockedForServiceCategories(t *testing.T) {
	for _, tc := range []struct {
		ip   string
		want bool
	}{
		{"127.0.0.1", false},
		{"127.255.255.254", false},
		{"::1", false},
		{"10.0.0.1", false},
		{"172.16.0.1", false},
		{"172.31.255.255", false},
		{"192.168.1.1", false},
		{"fc00::1", false},
		{"fd12:3456::1", false},
		{"169.254.169.254", true},
		{"fe80::1", true},
		{"224.0.0.1", true},
		{"ff02::1", true},
		{"0.0.0.0", true},
		{"::", true},
		{"93.184.216.34", false},
		{"8.8.8.8", false},
		{"2606:4700:4700::1111", false},
	} {
		if got := BlockedForService(net.ParseIP(tc.ip)); got != tc.want {
			t.Errorf("BlockedForService(%s) = %v, want %v", tc.ip, got, tc.want)
		}
	}
	if !BlockedForService(nil) {
		t.Fatal("BlockedForService(nil) = false, want true")
	}
}

func TestValidateStaticHostForService(t *testing.T) {
	for _, ok := range []string{
		"127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.10", "::1", "fc00::1", "fd12:3456::1",
		"localhost", "foo.localhost", "dc.example.com", "172.16.0.1.",
	} {
		if err := ValidateStaticHostForService(ok); err != nil {
			t.Errorf("service host %q rejected: %v", ok, err)
		}
	}
	for _, bad := range []string{
		"169.254.169.254", "fe80::1", "fe80::1%eth0", "224.0.0.1", "ff02::1", "0.0.0.0", "::",
	} {
		if err := ValidateStaticHostForService(bad); !errors.Is(err, ErrForbiddenAddress) {
			t.Errorf("ValidateStaticHostForService(%q) = %v, want ErrForbiddenAddress", bad, err)
		}
	}
	for _, empty := range []string{"", "  "} {
		if err := ValidateStaticHostForService(empty); err == nil {
			t.Errorf("ValidateStaticHostForService(%q) accepted", empty)
		}
	}
	// The strict guard still refuses private, loopback and localhost names.
	for _, bad := range []string{"127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.10", "fc00::1", "localhost"} {
		if err := ValidateStaticHost(bad); !errors.Is(err, ErrForbiddenAddress) {
			t.Errorf("ValidateStaticHost(%q) = %v, want ErrForbiddenAddress", bad, err)
		}
	}
}

func TestValidateHostForServiceResolvesDNS(t *testing.T) {
	old := lookupIPAddr
	t.Cleanup(func() { lookupIPAddr = old })
	lookupIPAddr = func(_ context.Context, host string) ([]net.IPAddr, error) {
		switch host {
		case "dc.corp.example":
			return []net.IPAddr{{IP: net.ParseIP("172.16.0.1")}}, nil
		case "smtp.corp.example":
			return []net.IPAddr{{IP: net.ParseIP("10.1.2.3")}}, nil
		case "public.example":
			return []net.IPAddr{{IP: net.ParseIP("93.184.216.34")}}, nil
		case "metadata.example":
			return []net.IPAddr{{IP: net.ParseIP("169.254.169.254")}}, nil
		case "mixed.example":
			return []net.IPAddr{{IP: net.ParseIP("10.1.2.3")}, {IP: net.ParseIP("fe80::1")}}, nil
		case "empty.example":
			return nil, nil
		default:
			return nil, errors.New("no such host")
		}
	}
	ctx := context.Background()
	for _, host := range []string{"dc.corp.example", "smtp.corp.example", "public.example", "localhost"} {
		if err := ValidateHostForService(ctx, host); err != nil {
			t.Errorf("ValidateHostForService(%q) = %v", host, err)
		}
	}
	for _, host := range []string{
		"metadata.example", "mixed.example", "169.254.169.254", "fe80::1", "224.0.0.1", "0.0.0.0",
	} {
		if err := ValidateHostForService(ctx, host); !errors.Is(err, ErrForbiddenAddress) {
			t.Errorf("ValidateHostForService(%q) = %v, want ErrForbiddenAddress", host, err)
		}
	}
	for _, host := range []string{"missing.example", "empty.example"} {
		if err := ValidateHostForService(ctx, host); err == nil {
			t.Errorf("ValidateHostForService(%q) accepted", host)
		}
	}
}

func TestServiceDialerAllowsLoopbackAndBlocksLinkLocal(t *testing.T) {
	ctx := context.Background()
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer lis.Close()
	accepted := make(chan struct{}, 1)
	go func() {
		c, err := lis.Accept()
		if err == nil {
			accepted <- struct{}{}
			_ = c.Close()
		}
	}()
	conn, err := NewDialerForService(time.Second).DialContext(ctx, "tcp", lis.Addr().String())
	if err != nil {
		t.Fatalf("dial loopback service target: %v", err)
	}
	_ = conn.Close()
	select {
	case <-accepted:
	case <-time.After(2 * time.Second):
		t.Fatal("loopback service target was never accepted")
	}
	for _, addr := range []string{
		"169.254.169.254:80", net.JoinHostPort("fe80::1", "80"), "224.0.0.1:80",
	} {
		if _, err := NewDialerForService(time.Second).DialContext(ctx, "tcp", addr); !errors.Is(err, ErrForbiddenAddress) {
			t.Errorf("service dial %s = %v, want ErrForbiddenAddress", addr, err)
		}
	}
	for _, addr := range []string{"127.0.0.1:80", "10.0.0.1:80", "172.16.0.1:80", "192.168.1.1:80"} {
		if err := controlForService("tcp", addr, nil); err != nil {
			t.Errorf("controlForService(%s) = %v, want nil", addr, err)
		}
	}
	for _, addr := range []string{
		"169.254.169.254:80", net.JoinHostPort("fe80::1", "80"), "224.0.0.1:80", "0.0.0.0:80", "[::]:80",
	} {
		if err := controlForService("tcp", addr, nil); !errors.Is(err, ErrForbiddenAddress) {
			t.Errorf("controlForService(%s) = %v, want ErrForbiddenAddress", addr, err)
		}
	}
}

func TestValidateURLRejectionRule(t *testing.T) {
	for _, ok := range []string{
		"http://93.184.216.34/hook",
		"https://93.184.216.34:8443/a?b=c",
		"https://hooks.slack.com/services/x",
	} {
		if err := ValidateURL(ok); err != nil {
			t.Errorf("public URL %q rejected: %v", ok, err)
		}
	}
	for _, bad := range []string{
		"", "ftp://93.184.216.34/x", "https://",
		"http://127.0.0.1/x", "http://[::1]/x", "http://10.0.0.1/x",
		"http://172.16.0.1/x", "http://192.168.1.1/x", "http://[fc00::1]/x",
		"http://169.254.169.254/x", "http://[fe80::1]/x", "http://224.0.0.1/x",
		"http://[ff02::1]/x", "http://0.0.0.0/x", "http://[::]/x",
		"http://localhost/x", "http://foo.localhost/x",
	} {
		err := ValidateURL(bad)
		if err == nil {
			t.Errorf("ValidateURL(%q) accepted", bad)
			continue
		}
		if strings.HasPrefix(bad, "http://") && !strings.Contains(err.Error(), "not allowed") {
			t.Errorf("ValidateURL(%q) = %v, want not allowed", bad, err)
		}
	}
}

func TestValidateHostResolvesDNS(t *testing.T) {
	old := lookupIPAddr
	t.Cleanup(func() { lookupIPAddr = old })
	lookupIPAddr = func(_ context.Context, host string) ([]net.IPAddr, error) {
		switch host {
		case "private.example":
			return []net.IPAddr{{IP: net.ParseIP("10.1.2.3")}}, nil
		case "mixed.example":
			return []net.IPAddr{{IP: net.ParseIP("93.184.216.34")}, {IP: net.ParseIP("127.0.0.1")}}, nil
		case "public.example":
			return []net.IPAddr{{IP: net.ParseIP("93.184.216.34")}}, nil
		default:
			return nil, errors.New("no such host")
		}
	}
	ctx := context.Background()
	for _, host := range []string{"private.example", "mixed.example"} {
		if err := ValidateHost(ctx, host); !errors.Is(err, ErrForbiddenAddress) {
			t.Errorf("ValidateHost(%q) = %v, want ErrForbiddenAddress", host, err)
		}
	}
	if err := ValidateHost(ctx, "public.example"); err != nil {
		t.Errorf("ValidateHost(public.example) = %v", err)
	}
	if err := ValidateHost(ctx, "missing.example"); err == nil {
		t.Error("ValidateHost(missing.example) accepted")
	}
	if err := ValidateHost(ctx, "127.0.0.1"); !errors.Is(err, ErrForbiddenAddress) {
		t.Errorf("ValidateHost literal = %v, want ErrForbiddenAddress", err)
	}
}

func TestDialerRejectsBlockedPeerBeforeConnect(t *testing.T) {
	ctx := context.Background()
	for _, addr := range []string{"127.0.0.1:1", "10.0.0.1:80", "169.254.169.254:80", "0.0.0.0:80", "[::1]:80"} {
		if _, err := DialContext(ctx, "tcp", addr); !errors.Is(err, ErrForbiddenAddress) {
			t.Errorf("DialContext(%s) = %v, want ErrForbiddenAddress", addr, err)
		}
	}
	if err := control("tcp", "127.0.0.1:80", nil); !errors.Is(err, ErrForbiddenAddress) {
		t.Errorf("control(loopback) = %v, want ErrForbiddenAddress", err)
	}
	if err := control("tcp", "93.184.216.34:80", nil); err != nil {
		t.Errorf("control(public) = %v", err)
	}
}

type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestClientRevalidatesEveryRedirect(t *testing.T) {
	var requests []string
	client := &http.Client{
		Timeout:       time.Second,
		CheckRedirect: CheckRedirect,
		Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
			requests = append(requests, r.URL.String())
			if len(requests) == 1 {
				return &http.Response{
					StatusCode: http.StatusFound,
					Header:     http.Header{"Location": []string{"http://10.0.0.1/secret"}},
					Body:       io.NopCloser(strings.NewReader("")),
					Request:    r,
				}, nil
			}
			return &http.Response{StatusCode: http.StatusOK, Body: io.NopCloser(strings.NewReader("ok")), Request: r}, nil
		}),
	}
	_, err := client.Get("https://93.184.216.34/start")
	if !errors.Is(err, ErrForbiddenAddress) {
		t.Fatalf("redirect error = %v, want ErrForbiddenAddress", err)
	}
	if len(requests) != 1 {
		t.Fatalf("round trips = %d %v, want 1 (redirect must be refused)", len(requests), requests)
	}

	// A public redirect still works.
	requests = nil
	client.Transport = roundTripFunc(func(r *http.Request) (*http.Response, error) {
		requests = append(requests, r.URL.String())
		if len(requests) == 1 {
			return &http.Response{
				StatusCode: http.StatusFound,
				Header:     http.Header{"Location": []string{"https://93.184.216.34/final"}},
				Body:       io.NopCloser(strings.NewReader("")),
				Request:    r,
			}, nil
		}
		return &http.Response{StatusCode: http.StatusOK, Body: io.NopCloser(strings.NewReader("ok")), Request: r}, nil
	})
	resp, err := client.Get("https://93.184.216.34/start")
	if err != nil {
		t.Fatalf("public redirect failed: %v", err)
	}
	resp.Body.Close()
	if len(requests) != 2 {
		t.Fatalf("public redirect requests = %v, want 2", requests)
	}

	// The default redirect cap is preserved.
	req, _ := http.NewRequest(http.MethodGet, "https://93.184.216.34/x", nil)
	if err := CheckRedirect(req, make([]*http.Request, 10)); err == nil {
		t.Fatal("11th redirect accepted")
	}
}

func TestNewClientInstallsGuardAndRedirectPolicy(t *testing.T) {
	c := NewClient(time.Second)
	if c.CheckRedirect == nil {
		t.Fatal("CheckRedirect not installed")
	}
	tr, ok := c.Transport.(*http.Transport)
	if !ok || tr.DialContext == nil {
		t.Fatalf("transport = %#v, want guarded *http.Transport", c.Transport)
	}
}
