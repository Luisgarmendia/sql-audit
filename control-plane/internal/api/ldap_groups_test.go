package api_test

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http/httptest"
	"reflect"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/auth"
)

type groupCall struct {
	cfg   auth.Config
	query string
}

func (f *fakeDir) SearchGroups(_ context.Context, cfg auth.Config, query string, _ int) ([]auth.Group, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.groupCalls = append(f.groupCalls, groupCall{cfg, query})
	if f.groupErr != nil {
		return nil, f.groupErr
	}
	return f.groups, nil
}

type codedErr struct {
	Error string `json:"error"`
	Code  string `json:"code"`
	// CertHosts is nil when the key is absent.
	CertHosts []string `json:"cert_hosts"`
}

func decodeErr(t *testing.T, body string) codedErr {
	t.Helper()
	var c codedErr
	if err := json.Unmarshal([]byte(body), &c); err != nil {
		t.Fatalf("decode %q: %v", body, err)
	}
	return c
}

func (e *loginEnv) saveLDAP(t *testing.T) {
	t.Helper()
	if w := e.admin("PUT", "/api/settings/ldap", ldapEnableBody); w.Code != 200 {
		t.Fatalf("save ldap: %d %s", w.Code, w.Body)
	}
}

const groupsPath = "/api/settings/ldap/groups"

func TestLDAPGroupSearchAccess(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	if w := e.call("GET", groupsPath+"?q=ad", "", "", ""); w.Code != 401 {
		t.Fatalf("unauthenticated = %d %s", w.Code, w.Body)
	}
	viewer := e.login(t, "bob", "pw-bob").Token
	if w := e.call("GET", groupsPath+"?q=ad", "", viewer, ""); w.Code != 403 {
		t.Fatalf("viewer = %d %s", w.Code, w.Body)
	}
	admin := e.login(t, "alice", "pw-alice").Token
	if w := e.call("GET", groupsPath+"?q=ad", "", admin, ""); w.Code != 200 {
		t.Fatalf("admin session = %d %s", w.Code, w.Body)
	}
	if n := len(e.dir.groupCalls); n != 1 {
		t.Fatalf("directory group searches = %d, want only the admin one", n)
	}
	if w := e.admin("POST", groupsPath+"?q=ad", `{}`); w.Code != 405 {
		t.Fatalf("POST = %d", w.Code)
	}
}

func TestLDAPGroupSearchNotConfigured(t *testing.T) {
	e := newLoginEnv(t)
	w := e.admin("GET", groupsPath+"?q=admins", "")
	got := decodeErr(t, w.Body.String())
	if w.Code != 400 || got.Error != "directory is not configured" || got.Code != "not_configured" {
		t.Fatalf("not configured = %d %s", w.Code, w.Body)
	}
	if len(e.dir.groupCalls) != 0 {
		t.Fatal("directory contacted without settings")
	}
}

func TestLDAPGroupSearchQueryTooShort(t *testing.T) {
	e := newLoginEnv(t)
	e.saveLDAP(t)
	for _, q := range []string{"", "a", "%20a%20", "%20%20%20"} {
		w := e.admin("GET", groupsPath+"?q="+q, "")
		got := decodeErr(t, w.Body.String())
		if w.Code != 400 || got.Code != "query_too_short" || got.Error != "query must be at least 2 characters" {
			t.Errorf("q=%q: %d %s", q, w.Code, w.Body)
		}
	}
	if len(e.dir.groupCalls) != 0 {
		t.Fatal("directory contacted for a short query")
	}
}

func TestLDAPGroupSearchQueryLengthCap(t *testing.T) {
	e := newLoginEnv(t)
	e.saveLDAP(t)
	// Multi-byte runes: the cap counts characters, not bytes.
	long := strings.Repeat("ñ", 129)
	w := e.admin("GET", groupsPath+"?q=%20"+long+"%20", "")
	got := decodeErr(t, w.Body.String())
	if w.Code != 400 || got.Code != "query_too_long" || got.Error != "query must be at most 128 characters" {
		t.Fatalf("129 runes: %d %s", w.Code, w.Body)
	}
	if len(e.dir.groupCalls) != 0 {
		t.Fatal("directory contacted for an over-long query")
	}
	ok := strings.Repeat("ñ", 128)
	if w := e.admin("GET", groupsPath+"?q="+ok, ""); w.Code != 200 {
		t.Fatalf("128 runes: %d %s", w.Code, w.Body)
	}
	if n := len(e.dir.groupCalls); n != 1 || e.dir.groupCalls[0].query != ok {
		t.Fatalf("group calls = %+v", e.dir.groupCalls)
	}
}

func TestLDAPGroupSearchReturnsGroupsWithSavedSettings(t *testing.T) {
	e := newLoginEnv(t)
	e.saveLDAP(t)
	e.dir.groups = []auth.Group{{Name: "Admins", DN: "CN=Admins,DC=test"}, {Name: "Auditors", DN: "CN=Auditors,DC=test"}}
	w := e.admin("GET", groupsPath+"?q=%20ad%20", "")
	var out struct {
		Groups    []auth.Group `json:"groups"`
		Truncated bool         `json:"truncated"`
	}
	_ = json.Unmarshal(w.Body.Bytes(), &out)
	if w.Code != 200 || len(out.Groups) != 2 || out.Groups[0].Name != "Admins" || out.Groups[0].DN != "CN=Admins,DC=test" || out.Truncated {
		t.Fatalf("search = %d %s", w.Code, w.Body)
	}
	if !strings.Contains(w.Body.String(), `"name":"Admins"`) || !strings.Contains(w.Body.String(), `"dn":"CN=Admins,DC=test"`) {
		t.Fatalf("shape = %s", w.Body)
	}
	c := e.dir.groupCalls[0]
	if c.query != "ad" || c.cfg.URL != "ldaps://dc.test:636" || c.cfg.BindDN != "cn=svc,dc=test" || c.cfg.BindPassword != "svc-secret" || c.cfg.BaseDN != "dc=test" {
		t.Fatalf("search call = %+v", c)
	}
	if strings.Contains(w.Body.String(), "svc-secret") {
		t.Fatal("bind password leaked")
	}
}

func TestLDAPGroupSearchBoundsResults(t *testing.T) {
	e := newLoginEnv(t)
	e.saveLDAP(t)
	for i := 0; i < 40; i++ {
		e.dir.groups = append(e.dir.groups, auth.Group{Name: fmt.Sprintf("g%02d", i), DN: fmt.Sprintf("CN=g%02d,DC=test", i)})
	}
	w := e.admin("GET", groupsPath+"?q=g", "")
	if w.Code != 400 {
		t.Fatalf("one char = %d", w.Code)
	}
	w = e.admin("GET", groupsPath+"?q=gr", "")
	var out struct {
		Groups    []auth.Group `json:"groups"`
		Truncated bool         `json:"truncated"`
	}
	_ = json.Unmarshal(w.Body.Bytes(), &out)
	if w.Code != 200 || len(out.Groups) != 25 || !out.Truncated {
		t.Fatalf("bounded = %d groups=%d truncated=%v", w.Code, len(out.Groups), out.Truncated)
	}
}

func TestLDAPGroupSearchEmptyIsEmptyList(t *testing.T) {
	e := newLoginEnv(t)
	e.saveLDAP(t)
	w := e.admin("GET", groupsPath+"?q=zz", "")
	if w.Code != 200 || !strings.Contains(w.Body.String(), `"groups":[]`) {
		t.Fatalf("empty = %d %s", w.Code, w.Body)
	}
}

func TestLDAPGroupSearchErrorCodes(t *testing.T) {
	curated := map[string]string{
		auth.CodeUnreachable: "the directory server could not be reached",
		auth.CodeTLS:         "the directory TLS connection failed",
		auth.CodeBindFailed:  "the directory server rejected the bind credentials",
	}
	for _, tc := range []struct{ name, code string }{
		{auth.CodeUnreachable, "unreachable"}, {auth.CodeTLS, "tls"}, {auth.CodeBindFailed, "bind_failed"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			e := newLoginEnv(t)
			e.saveLDAP(t)
			e.dir.groupErr = &auth.DirectoryError{Code: tc.name, Err: errors.New("boom")}
			w := e.admin("GET", groupsPath+"?q=ad", "")
			got := decodeErr(t, w.Body.String())
			if w.Code != 502 || got.Code != tc.code || got.Error != curated[tc.code] {
				t.Fatalf("%d %s", w.Code, w.Body)
			}
			if strings.Contains(w.Body.String(), "boom") {
				t.Fatalf("raw error leaked: %s", w.Body)
			}
		})
	}
	e := newLoginEnv(t)
	e.saveLDAP(t)
	e.dir.groupErr = io.ErrUnexpectedEOF
	w := e.admin("GET", groupsPath+"?q=ad", "")
	got := decodeErr(t, w.Body.String())
	if w.Code != 502 || got.Code != "directory_error" || got.Error != "the directory request failed" {
		t.Fatalf("unclassified = %d %s", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), "unexpected EOF") {
		t.Fatalf("raw error leaked: %s", w.Body)
	}
}

func TestLDAPTestEndpointErrorCodes(t *testing.T) {
	e := newLoginEnv(t)
	check := func(body string, status int, msg, code string) {
		t.Helper()
		w := e.admin("POST", "/api/settings/ldap/test", body)
		got := decodeErr(t, w.Body.String())
		if w.Code != status || got.Error != msg || got.Code != code {
			t.Errorf("%s: got %d %s, want %d %q %q", body, w.Code, w.Body, status, msg, code)
		}
	}
	ok := `{"username":"bob","password":"pw-bob"}`
	check(ok, 400, "directory is not configured", "not_configured")
	e.saveLDAP(t)
	check(`{"username":"bob","password":""}`, 400, "username and password are required", "credentials_required")
	check(`{"username":"bob","password":"bad"}`, 401, "invalid username or password", "invalid_credentials")
	check(`{"username":"carol","password":"pw-carol"}`, 403, "user is not in an allowed group", "not_in_group")
	e.dir.ambiguous = 2
	check(ok, 400, "user filter matched more than one entry; check user_filter", "ambiguous_user")
	e.dir.ambiguous = 0
	curated := map[string]string{
		auth.CodeUnreachable: "the directory server could not be reached",
		auth.CodeTLS:         "the directory TLS connection failed",
		auth.CodeBindFailed:  "the directory server rejected the bind credentials",
	}
	for _, c := range []string{auth.CodeUnreachable, auth.CodeTLS, auth.CodeBindFailed} {
		e.dir.err = &auth.DirectoryError{Code: c, Err: errors.New("boom")}
		check(ok, 502, curated[c], c)
	}
	e.dir.err = io.ErrUnexpectedEOF
	check(ok, 502, "the directory request failed", "directory_error")
}

func TestLDAPCertHostsOnTLSErrors(t *testing.T) {
	hostErr := &auth.DirectoryError{Code: auth.CodeTLS, Err: errors.New("boom"), CertHosts: []string{"dc01.example.edu"}}
	e := newLoginEnv(t)
	e.saveLDAP(t)
	e.dir.groupErr = hostErr
	e.dir.err = hostErr
	for name, w := range map[string]*httptest.ResponseRecorder{
		"groups": e.admin("GET", groupsPath+"?q=ad", ""),
		"test":   e.admin("POST", "/api/settings/ldap/test", `{"username":"bob","password":"pw-bob"}`),
	} {
		got := decodeErr(t, w.Body.String())
		if w.Code != 502 || got.Code != "tls" || !reflect.DeepEqual(got.CertHosts, []string{"dc01.example.edu"}) {
			t.Errorf("%s: %d %s", name, w.Code, w.Body)
		}
	}
}

func TestLDAPCertHostsOmittedForOtherErrors(t *testing.T) {
	e := newLoginEnv(t)
	e.saveLDAP(t)
	tlsNoHosts := &auth.DirectoryError{Code: auth.CodeTLS, Err: errors.New("boom")}
	for _, err := range []error{tlsNoHosts, &auth.DirectoryError{Code: auth.CodeUnreachable, Err: errors.New("boom")}} {
		e.dir.groupErr = err
		e.dir.err = err
		for name, w := range map[string]*httptest.ResponseRecorder{
			"groups": e.admin("GET", groupsPath+"?q=ad", ""),
			"test":   e.admin("POST", "/api/settings/ldap/test", `{"username":"bob","password":"pw-bob"}`),
		} {
			if w.Code != 502 || strings.Contains(w.Body.String(), "cert_hosts") {
				t.Errorf("%s: %d %s", name, w.Code, w.Body)
			}
		}
	}
}
