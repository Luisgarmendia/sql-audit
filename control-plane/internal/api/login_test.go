package api_test

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

type fakeUser struct {
	password string
	user     auth.User
	noGroup  bool
}

// fakeDir is an in-memory directory; it records every call so tests can prove
// the directory was (not) contacted.
type fakeDir struct {
	mu    sync.Mutex
	users map[string]fakeUser
	calls []string
	cfgs  []auth.Config
	err   error
	// ambiguous makes every lookup fail as a multi-match user filter.
	ambiguous int

	groups     []auth.Group
	groupErr   error
	groupCalls []groupCall
}

func (f *fakeDir) Authenticate(_ context.Context, cfg auth.Config, username, password string) (auth.User, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.calls = append(f.calls, username)
	f.cfgs = append(f.cfgs, cfg)
	if f.err != nil {
		return auth.User{}, f.err
	}
	if f.ambiguous > 0 {
		return auth.User{}, &auth.AmbiguousUserError{Matches: f.ambiguous}
	}
	u, ok := f.users[strings.ToLower(auth.NormalizeUsername(username))]
	if !ok || password == "" || u.password != password {
		return auth.User{}, auth.ErrInvalidCredentials
	}
	if u.noGroup {
		return auth.User{}, auth.ErrNotInGroup
	}
	return u.user, nil
}

func (f *fakeDir) callCount() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.calls)
}

type loginEnv struct {
	h     http.Handler
	st    *store.Store
	dir   *fakeDir
	logs  *bytes.Buffer
	clock *time.Time
}

func (e *loginEnv) advance(d time.Duration) { *e.clock = e.clock.Add(d) }

func newLoginEnv(t *testing.T) *loginEnv { return newLoginEnvDelay(t, 0) }

func newLoginEnvDelay(t *testing.T, delay time.Duration) *loginEnv {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	dir := &fakeDir{users: map[string]fakeUser{
		"alice": {password: "pw-alice", user: auth.User{Username: "alice", DisplayName: "Alice Admin", Role: auth.RoleAdmin}},
		"bob":   {password: "pw-bob", user: auth.User{Username: "bob", DisplayName: "Bob Viewer", Role: auth.RoleViewer}},
		"carol": {password: "pw-carol", noGroup: true},
	}}
	logs := &bytes.Buffer{}
	clock := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	key := bytes.Repeat([]byte{9}, 32)
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(logs, nil)), testAdminToken,
		api.WithSMTPSettings(rules.NewSMTPSettings(rules.SMTPConfig{}), key),
		api.WithDirectory(dir), api.WithClock(func() time.Time { return clock }), api.WithLoginFailureDelay(delay))
	return &loginEnv{h: h, st: st, dir: dir, logs: logs, clock: &clock}
}

func (e *loginEnv) call(method, target, body, token, remote string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "127.0.0.1:8080"
	if remote != "" {
		r.RemoteAddr = remote
	}
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	w := httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	return w
}

func (e *loginEnv) admin(method, target, body string) *httptest.ResponseRecorder {
	return e.call(method, target, body, testAdminToken, "")
}

const ldapEnableBody = `{"enabled":true,"url":"ldaps://dc.test:636","bind_dn":"cn=svc,dc=test","bind_password":"svc-secret","base_dn":"dc=test","admin_group_dn":"cn=admins,dc=test","viewer_group_dn":"cn=viewers,dc=test","session_hours":2}`

func (e *loginEnv) enable(t *testing.T) {
	t.Helper()
	if w := e.admin("PUT", "/api/settings/ldap", ldapEnableBody); w.Code != 200 {
		t.Fatalf("enable ldap: %d %s", w.Code, w.Body)
	}
}

func loginBody(user, pass string) string {
	b, _ := json.Marshal(map[string]string{"username": user, "password": pass})
	return string(b)
}

type loginOut struct {
	Token     string    `json:"token"`
	ExpiresAt string    `json:"expires_at"`
	User      auth.User `json:"user"`
}

func (e *loginEnv) login(t *testing.T, user, pass string) loginOut {
	t.Helper()
	w := e.call("POST", "/api/auth/login", loginBody(user, pass), "", "")
	if w.Code != 200 {
		t.Fatalf("login %s: %d %s", user, w.Code, w.Body)
	}
	var out loginOut
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func TestLoginNotConfiguredIs503(t *testing.T) {
	e := newLoginEnv(t)
	check := func(label string) {
		t.Helper()
		w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", "")
		if w.Code != 503 || strings.TrimSpace(w.Body.String()) != `{"error":"directory login is not configured"}` {
			t.Fatalf("%s: %d %s", label, w.Code, w.Body)
		}
	}
	check("never configured")
	if w := e.admin("PUT", "/api/settings/ldap", `{"enabled":false,"base_dn":"dc=test"}`); w.Code != 200 {
		t.Fatalf("save disabled: %d %s", w.Code, w.Body)
	}
	check("disabled")
	if e.dir.callCount() != 0 {
		t.Fatal("directory must not be contacted")
	}
}

type meOut struct {
	User      auth.User `json:"user"`
	ExpiresAt *string   `json:"expires_at"`
	Method    string    `json:"method"`
}

func TestLoginSuccessAndMe(t *testing.T) {
	for _, tc := range []struct{ typed, pass, username, role string }{
		{"alice", "pw-alice", "alice", "admin"},
		{`CONTOSO\bob`, "pw-bob", "bob", "viewer"},
		{"bob@contoso.local", "pw-bob", "bob", "viewer"},
	} {
		t.Run(tc.typed, func(t *testing.T) {
			e := newLoginEnv(t)
			e.enable(t)
			out := e.login(t, tc.typed, tc.pass)
			if out.User.Username != tc.username || out.User.Role != tc.role || len(out.Token) != 43 {
				t.Fatalf("login = %+v", out)
			}
			if out.ExpiresAt != "2026-05-01T11:00:00Z" { // session_hours = 2
				t.Fatalf("expires_at = %q", out.ExpiresAt)
			}
			// only the hash is stored
			if _, err := e.st.SessionByHash(context.Background(), out.Token); err == nil {
				t.Fatal("raw token must not be a session key")
			}
			if _, err := e.st.SessionByHash(context.Background(), auth.HashToken(out.Token)); err != nil {
				t.Fatalf("hashed token not stored: %v", err)
			}
			w := e.call("GET", "/api/auth/me", "", out.Token, "")
			var me meOut
			_ = json.Unmarshal(w.Body.Bytes(), &me)
			if w.Code != 200 || me.User != out.User || me.Method != "ldap" || me.ExpiresAt == nil || *me.ExpiresAt != out.ExpiresAt {
				t.Fatalf("me = %d %s", w.Code, w.Body)
			}
			if cfg := e.dir.cfgs[0]; cfg.BindPassword != "svc-secret" || cfg.URL != "ldaps://dc.test:636" {
				t.Fatalf("directory got cfg %+v", cfg)
			}
		})
	}
}

func TestLoginResponseIsNotCacheable(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("login = %d %s", w.Code, w.Body)
	}
	if got := w.Header().Get("Cache-Control"); got != "no-store" {
		t.Fatalf("login Cache-Control = %q, want no-store", got)
	}
}

func TestMeForAdminToken(t *testing.T) {
	e := newLoginEnv(t)
	w := e.admin("GET", "/api/auth/me", "")
	var me meOut
	_ = json.Unmarshal(w.Body.Bytes(), &me)
	if w.Code != 200 || me.Method != "admin_token" || me.User.Role != "admin" || me.ExpiresAt != nil {
		t.Fatalf("me = %d %s", w.Code, w.Body)
	}
}

func TestLoginNotInGroupIs403(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	w := e.call("POST", "/api/auth/login", loginBody("carol", "pw-carol"), "", "")
	if w.Code != 403 || strings.TrimSpace(w.Body.String()) != `{"error":"user is not in an allowed group"}` {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
}

func TestLoginFailuresAreIdentical401(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	const want = `{"error":"invalid username or password"}`
	for _, body := range []string{loginBody("alice", "wrong"), loginBody("nobody", "pw-alice"), loginBody("", "x"), loginBody("alice", "")} {
		w := e.call("POST", "/api/auth/login", body, "", "")
		if w.Code != 401 || strings.TrimSpace(w.Body.String()) != want {
			t.Fatalf("%s: %d %s", body, w.Code, w.Body)
		}
	}
}

func TestLoginEmptyPasswordNeverReachesDirectory(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	if w := e.call("POST", "/api/auth/login", loginBody("alice", ""), "", ""); w.Code != 401 {
		t.Fatalf("status = %d", w.Code)
	}
	if e.dir.callCount() != 0 {
		t.Fatalf("directory called %d times for an empty password", e.dir.callCount())
	}
}

func TestLoginFilterInjectionAttemptIs401(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	w := e.call("POST", "/api/auth/login", loginBody("*)(sAMAccountName=*", "x"), "", "")
	if w.Code != 401 {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
}

func TestLoginDirectoryErrorIs502WithoutLeak(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	e.dir.err = fmt.Errorf("dial tcp 10.1.1.1:636: refused")
	w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", "")
	if w.Code != 502 || strings.Contains(w.Body.String(), "10.1.1.1") {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
}

func TestLoginThrottlingLockoutAndExpiry(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	for i := 0; i < 5; i++ {
		if w := e.call("POST", "/api/auth/login", loginBody("alice", "bad"), "", "198.51.100.1:5000"); w.Code != 401 {
			t.Fatalf("attempt %d = %d", i, w.Code)
		}
	}
	calls := e.dir.callCount()
	// locked per username even from another IP, and the right password is refused
	w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", "198.51.100.2:5000")
	if w.Code != 429 || w.Header().Get("Retry-After") == "" {
		t.Fatalf("locked user: %d %s", w.Code, w.Body)
	}
	if e.dir.callCount() != calls {
		t.Fatal("directory must not be contacted while locked out")
	}
	// 5 failures for one username do not lock the shared IP for others
	if w := e.call("POST", "/api/auth/login", loginBody("bob", "pw-bob"), "", "198.51.100.1:6000"); w.Code != 200 {
		t.Fatalf("other user from same ip: %d %s", w.Code, w.Body)
	}
	// a different user from a different IP is unaffected
	if w := e.call("POST", "/api/auth/login", loginBody("bob", "pw-bob"), "", "198.51.100.3:1"); w.Code != 200 {
		t.Fatalf("unrelated login: %d %s", w.Code, w.Body)
	}
	e.advance(5*time.Minute + time.Second)
	if w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", "198.51.100.1:5000"); w.Code != 200 {
		t.Fatalf("after lockout expiry: %d %s", w.Code, w.Body)
	}
	logs := e.logs.String()
	for _, want := range []string{"login_lockout", "login_failure", "login_success", "username=alice", "client_ip=198.51.100.1", "reason=invalid_credentials", "reason=locked_out"} {
		if !strings.Contains(logs, want) {
			t.Errorf("audit log missing %q:\n%s", want, logs)
		}
	}
	for _, leaked := range []string{"pw-alice", "pw-bob", "bad", "svc-secret"} {
		if strings.Contains(logs, leaked) {
			t.Errorf("log leaks %q", leaked)
		}
	}
}

func TestSuccessfulLoginResetsUserFailures(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	for i := 0; i < 4; i++ {
		e.call("POST", "/api/auth/login", loginBody("alice", "bad"), "", fmt.Sprintf("203.0.113.%d:1", i+1))
	}
	e.login(t, "alice", "pw-alice")
	for i := 0; i < 4; i++ {
		if w := e.call("POST", "/api/auth/login", loginBody("alice", "bad"), "", fmt.Sprintf("203.0.113.%d:1", i+10)); w.Code != 401 {
			t.Fatalf("failure %d after reset = %d", i, w.Code)
		}
	}
}

func TestSessionExpiryAndPurge(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	out := e.login(t, "bob", "pw-bob")
	if w := e.call("GET", "/api/events", "", out.Token, ""); w.Code != 200 {
		t.Fatalf("fresh session = %d", w.Code)
	}
	e.advance(2*time.Hour - time.Second)
	if w := e.call("GET", "/api/events", "", out.Token, ""); w.Code != 200 {
		t.Fatalf("session just before expiry = %d", w.Code)
	}
	e.advance(time.Second)
	if w := e.call("GET", "/api/events", "", out.Token, ""); w.Code != 401 {
		t.Fatalf("expired session = %d", w.Code)
	}
	if _, err := e.st.SessionByHash(context.Background(), auth.HashToken(out.Token)); err == nil {
		t.Fatal("expired session must be deleted on use")
	}
	e.login(t, "bob", "pw-bob")
	e.advance(3 * time.Hour)
	if n, err := e.st.PurgeExpiredSessions(context.Background(), *e.clock); err != nil || n != 1 {
		t.Fatalf("purge = %d, %v", n, err)
	}
}

func TestSessionHardMaximumLifetime(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	if w := e.admin("PUT", "/api/settings/ldap", `{"session_hours":168}`); w.Code != 200 {
		t.Fatalf("save 168 hours = %d %s", w.Code, w.Body)
	}
	for _, hours := range []int{169, 720} {
		w := e.admin("PUT", "/api/settings/ldap", fmt.Sprintf(`{"session_hours":%d}`, hours))
		if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), "session_hours must be between 1 and 168") {
			t.Fatalf("%d hours = %d %s, want 400 range error", hours, w.Code, w.Body)
		}
		if got := e.admin("GET", "/api/settings/ldap", "").Body.String(); !strings.Contains(got, `"session_hours":168`) {
			t.Fatalf("rejected %d changed stored session_hours: %s", hours, got)
		}
	}

	out := e.login(t, "alice", "pw-alice")
	if want := e.clock.Add(168 * time.Hour).UTC().Format(time.RFC3339); out.ExpiresAt != want {
		t.Fatalf("expires_at = %q, want %q", out.ExpiresAt, want)
	}
	// Demoting the directory user does not rewrite the existing session, but
	// the cached admin role cannot outlive the hard 168 h bound.
	e.dir.users["alice"] = fakeUser{password: "pw-alice", user: auth.User{Username: "alice", DisplayName: "Alice Admin", Role: auth.RoleViewer}}
	e.advance(167 * time.Hour)
	if w := e.call("GET", "/api/settings/ldap", "", out.Token, ""); w.Code != 200 {
		t.Fatalf("session inside bound = %d %s", w.Code, w.Body)
	}
	e.advance(time.Hour)
	if w := e.call("GET", "/api/auth/me", "", out.Token, ""); w.Code != http.StatusUnauthorized {
		t.Fatalf("session at hard maximum = %d %s, want 401", w.Code, w.Body)
	}
	if _, err := e.st.SessionByHash(context.Background(), auth.HashToken(out.Token)); err == nil {
		t.Fatal("hard-expired session must be deleted on use")
	}

	// A stored pre-upgrade session_hours above the cap is clamped on login.
	key := bytes.Repeat([]byte{9}, 32)
	cfg := store.LDAPSettings{
		Enabled: true, URL: "ldaps://dc.test:636", BindPassword: "svc-secret", BaseDN: "dc=test",
		UserFilter: auth.DefaultUserFilter, AdminGroupDN: "cn=admins,dc=test", ViewerGroupDN: "cn=viewers,dc=test", SessionHours: 720,
	}
	if err := e.st.SaveLDAP(context.Background(), key, cfg); err != nil {
		t.Fatal(err)
	}
	clamped := e.login(t, "alice", "pw-alice")
	if want := e.clock.Add(168 * time.Hour).UTC().Format(time.RFC3339); clamped.ExpiresAt != want {
		t.Fatalf("clamped expires_at = %q, want %q", clamped.ExpiresAt, want)
	}

	// A pre-existing session row whose expires_at exceeds created_at + 168 h is
	// still rejected at the hard bound.
	now := *e.clock
	direct := "legacy-long-session"
	if err := e.st.CreateSession(context.Background(), store.Session{
		TokenHash: auth.HashToken(direct), Username: "alice", DisplayName: "Alice Admin", Role: auth.RoleAdmin,
		CreatedAt: now, ExpiresAt: now.Add(720 * time.Hour), LastSeenAt: now,
	}); err != nil {
		t.Fatal(err)
	}
	e.advance(168 * time.Hour)
	if w := e.call("GET", "/api/auth/me", "", direct, ""); w.Code != http.StatusUnauthorized {
		t.Fatalf("over-long stored session = %d %s, want 401", w.Code, w.Body)
	}
}

func TestAdminRevokeSessionCascadesToUserSessions(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	alice := e.login(t, "alice", "pw-alice")
	bobA := e.login(t, "bob", "pw-bob")
	time.Sleep(1 * time.Millisecond)
	bobB := e.login(t, "bob", "pw-bob")
	id := store.SessionID(auth.HashToken(bobA.Token))
	if w := e.admin("DELETE", "/api/auth/sessions/"+id, ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"revoked":true}` {
		t.Fatalf("revoke bob session = %d %s", w.Code, w.Body)
	}
	for _, tok := range []string{bobA.Token, bobB.Token} {
		if w := e.call("GET", "/api/auth/me", "", tok, ""); w.Code != http.StatusUnauthorized {
			t.Fatalf("revoked bob token = %d %s, want 401", w.Code, w.Body)
		}
	}
	if w := e.call("GET", "/api/auth/me", "", alice.Token, ""); w.Code != http.StatusOK {
		t.Fatalf("unrelated alice session = %d %s, want 200", w.Code, w.Body)
	}
}

func TestLogoutRevokes(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	out := e.login(t, "alice", "pw-alice")
	if w := e.call("POST", "/api/auth/logout", "", out.Token, ""); w.Code != 200 {
		t.Fatalf("logout = %d %s", w.Code, w.Body)
	}
	if w := e.call("GET", "/api/auth/me", "", out.Token, ""); w.Code != 401 {
		t.Fatalf("revoked token = %d", w.Code)
	}
	// admin token logout is a no-op: break-glass keeps working
	if w := e.admin("POST", "/api/auth/logout", ""); w.Code != 200 {
		t.Fatalf("admin logout = %d", w.Code)
	}
	if w := e.admin("GET", "/api/auth/me", ""); w.Code != 200 {
		t.Fatalf("admin token after logout = %d", w.Code)
	}
}

func TestUnauthenticatedAndBadTokens(t *testing.T) {
	e := newLoginEnv(t)
	for _, tc := range []struct{ method, path, token string }{
		{"GET", "/api/events", ""}, {"GET", "/api/events", "garbage"}, {"GET", "/api/auth/me", ""}, {"POST", "/api/auth/logout", "garbage"},
	} {
		w := e.call(tc.method, tc.path, "", tc.token, "")
		if w.Code != 401 || strings.TrimSpace(w.Body.String()) != `{"error":"unauthorized"}` {
			t.Fatalf("%s %s: %d %s", tc.method, tc.path, w.Code, w.Body)
		}
	}
	if w := e.call("GET", "/", "", "", ""); w.Code == 401 {
		t.Fatal("static UI must stay public")
	}
}

func TestViewerRoleEnforcement(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	tok := e.login(t, "bob", "pw-bob").Token
	forbidden := `{"error":"forbidden"}`
	for _, tc := range []struct{ method, path string }{
		{"POST", "/api/instances"}, {"PATCH", "/api/instances/x"}, {"POST", "/api/instances/x"}, {"DELETE", "/api/events/x"},
		{"POST", "/api/followed-tables"}, {"DELETE", "/api/followed-tables?instance_id=i&database_name=d&schema_name=s&table_name=t"},
		{"POST", "/api/alarm-rules"}, {"PUT", "/api/alarm-rules/x"}, {"DELETE", "/api/alarm-rules/x"},
		{"POST", "/api/incidents/x/ack"}, {"POST", "/api/exclusions"}, {"DELETE", "/api/exclusions/x"},
		{"POST", "/api/backup"}, {"GET", "/api/backup"},
		{"GET", "/api/settings/smtp"}, {"PUT", "/api/settings/smtp"}, {"POST", "/api/settings/smtp/test"},
		{"GET", "/api/settings/ldap"}, {"PUT", "/api/settings/ldap"}, {"POST", "/api/settings/ldap/test"},
		{"GET", "/api/instances/x/agent-bundle?os=linux"}, {"GET", "/api/instances/x/agent-installer?os=linux"},
		{"GET", "/api/update/installer"},
		{"GET", "/api/instances/x/scripts/some-script"},
		{"POST", "/api/session"},
	} {
		w := e.call(tc.method, tc.path, `{}`, tok, "")
		if w.Code != 403 || strings.TrimSpace(w.Body.String()) != forbidden {
			t.Errorf("viewer %s %s = %d %s, want 403", tc.method, tc.path, w.Code, w.Body)
		}
	}
	for _, path := range []string{"/api/events", "/api/instances", "/api/instances/sql-01", "/api/agents", "/api/overview", "/api/dashboard",
		"/api/alarm-rules", "/api/incidents", "/api/exclusions", "/api/storage", "/api/databases", "/api/session", "/api/instances/x/scripts",
		"/api/inventories/databases", "/api/inventories/tables?instance_id=i&database_name=d", "/api/followed-tables"} {
		if w := e.call("GET", path, "", tok, ""); w.Code == 403 || w.Code == 401 {
			t.Errorf("viewer GET %s = %d, want allowed", path, w.Code)
		}
	}
	if w := e.call("POST", "/api/auth/logout", "", tok, ""); w.Code != 200 {
		t.Errorf("viewer logout = %d", w.Code)
	}
}

func TestAdminSessionAndBreakGlassHaveFullAccess(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	tok := e.login(t, "alice", "pw-alice").Token
	for _, token := range []string{tok, testAdminToken} {
		for _, path := range []string{"/api/settings/ldap", "/api/settings/smtp"} {
			if w := e.call("GET", path, "", token, ""); w.Code != 200 {
				t.Errorf("admin GET %s = %d", path, w.Code)
			}
		}
		if w := e.call("POST", "/api/incidents/none/ack", "", token, ""); w.Code == 403 || w.Code == 401 {
			t.Errorf("admin POST incident = %d", w.Code)
		}
	}
}

func TestLDAPSettingsDefaultsAndSecretNeverReturned(t *testing.T) {
	e := newLoginEnv(t)
	w := e.admin("GET", "/api/settings/ldap", "")
	const defaults = `{"enabled":false,"url":"ldaps://dc.example.com:636","start_tls":false,"insecure_skip_verify":false,"ca_pem":"","bind_dn":"","bind_password_set":false,"base_dn":"","user_filter":"(&(objectClass=user)(sAMAccountName={username}))","admin_group_dn":"","viewer_group_dn":"","session_hours":8}`
	var gotJSON, wantJSON map[string]any
	_ = json.Unmarshal(w.Body.Bytes(), &gotJSON)
	_ = json.Unmarshal([]byte(defaults), &wantJSON)
	if w.Code != 200 || !reflect.DeepEqual(gotJSON, wantJSON) {
		t.Fatalf("defaults: %d %s", w.Code, w.Body)
	}
	e.enable(t)
	for _, w := range []*httptest.ResponseRecorder{e.admin("GET", "/api/settings/ldap", ""), e.admin("PUT", "/api/settings/ldap", ldapEnableBody)} {
		if w.Code != 200 || strings.Contains(w.Body.String(), "svc-secret") || !strings.Contains(w.Body.String(), `"bind_password_set":true`) {
			t.Fatalf("settings view: %d %s", w.Code, w.Body)
		}
	}
	tok := e.login(t, "alice", "pw-alice").Token
	e.call("PUT", "/api/settings/ldap", `{"session_hours":3}`, tok, "") // empty bind_password keeps the stored one
	e.login(t, "alice", "pw-alice")
	if got := e.dir.cfgs[len(e.dir.cfgs)-1].BindPassword; got != "svc-secret" {
		t.Fatalf("bind password after update = %q", got)
	}
}

func TestLDAPSettingsPasswordRequiredWhenEndpointChanges(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	for _, body := range []string{
		`{"url":"ldaps://evil.test:636"}`,
		`{"bind_dn":"cn=other,dc=test"}`,
		`{"url":"ldaps://evil.test:636","bind_password":""}`,
	} {
		w := e.admin("PUT", "/api/settings/ldap", body)
		if w.Code != 400 || !strings.Contains(w.Body.String(), "bind_password required when url or bind_dn changes") {
			t.Fatalf("%s: %d %s", body, w.Code, w.Body)
		}
	}
	cur := e.admin("GET", "/api/settings/ldap", "").Body.String()
	if !strings.Contains(cur, `"url":"ldaps://dc.test:636"`) || !strings.Contains(cur, `"bind_dn":"cn=svc,dc=test"`) {
		t.Fatalf("rejected change altered settings: %s", cur)
	}
	if w := e.admin("PUT", "/api/settings/ldap", `{"url":"ldaps://dc2.test:636","bind_password":"new-secret"}`); w.Code != 200 {
		t.Fatalf("with password: %d %s", w.Code, w.Body)
	}
	e.login(t, "alice", "pw-alice")
	if cfg := e.dir.cfgs[len(e.dir.cfgs)-1]; cfg.URL != "ldaps://dc2.test:636" || cfg.BindPassword != "new-secret" {
		t.Fatalf("cfg = %+v", cfg)
	}
}

func TestLDAPSettingsTargetPolicy(t *testing.T) {
	t.Cleanup(api.SetLDAPTargetCheckForTest(nil))
	for _, raw := range []string{
		"ldaps://127.0.0.1:636", "ldaps://10.0.0.5:636", "ldaps://172.16.0.1:636",
		"ldaps://192.168.1.5:636", "ldaps://[::1]:636", "ldaps://[fc00::1]:636",
		"ldaps://localhost:636",
	} {
		t.Run("accept "+raw, func(t *testing.T) {
			e := newLoginEnv(t)
			body := fmt.Sprintf(`{"enabled":true,"url":"%s","base_dn":"dc=test","admin_group_dn":"cn=a"}`, raw)
			w := e.admin("PUT", "/api/settings/ldap", body)
			if w.Code != http.StatusOK {
				t.Fatalf("PUT = %d %s, want 200", w.Code, w.Body)
			}
			got := e.admin("GET", "/api/settings/ldap", "").Body.String()
			if !strings.Contains(got, fmt.Sprintf(`"url":"%s"`, raw)) || !strings.Contains(got, `"enabled":true`) {
				t.Fatalf("settings = %s", got)
			}
		})
	}
	for _, raw := range []string{
		"ldaps://169.254.169.254:636", "ldaps://[fe80::1]:636", "ldaps://224.0.0.1:636",
		"ldaps://[ff02::1]:636", "ldaps://0.0.0.0:636", "ldaps://[::]:636",
	} {
		t.Run("reject "+raw, func(t *testing.T) {
			e := newLoginEnv(t)
			body := fmt.Sprintf(`{"enabled":true,"url":"%s","base_dn":"dc=test","admin_group_dn":"cn=a"}`, raw)
			w := e.admin("PUT", "/api/settings/ldap", body)
			if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), "not allowed") {
				t.Errorf("%s: %d %s, want 400 not allowed", raw, w.Code, w.Body)
			}
			if got := e.admin("GET", "/api/settings/ldap", "").Body.String(); !strings.Contains(got, `"enabled":false`) || !strings.Contains(got, `"url":"ldaps://dc.example.com:636"`) {
				t.Errorf("%s: rejected URL changed settings: %s", raw, got)
			}
		})
	}
}

func TestLDAPLoginWithPrivateDirectoryAddress(t *testing.T) {
	t.Cleanup(api.SetLDAPTargetCheckForTest(nil))
	e := newLoginEnv(t)
	const body = `{"enabled":true,"url":"ldaps://172.16.0.1:636","bind_dn":"cn=svc,dc=test","bind_password":"svc-secret","base_dn":"dc=test","admin_group_dn":"cn=admins,dc=test","session_hours":2}`
	if w := e.admin("PUT", "/api/settings/ldap", body); w.Code != http.StatusOK {
		t.Fatalf("save private directory: %d %s", w.Code, w.Body)
	}
	out := e.login(t, "alice", "pw-alice")
	if out.User.Username != "alice" || out.User.Role != auth.RoleAdmin {
		t.Fatalf("login = %+v", out)
	}
	if cfg := e.dir.cfgs[len(e.dir.cfgs)-1]; cfg.URL != "ldaps://172.16.0.1:636" {
		t.Fatalf("directory got cfg %+v", cfg)
	}
}

func TestLDAPSettingsValidation(t *testing.T) {
	for name, tc := range map[string]struct{ body, msg string }{
		"plain ldap":        {`{"url":"ldap://dc.test:389"}`, "start_tls"},
		"plain ldap enable": {`{"enabled":true,"url":"ldap://dc.test:389","base_dn":"dc=t","admin_group_dn":"cn=a"}`, "start_tls"},
		"bad scheme":        {`{"url":"http://dc.test"}`, "url must be"},
		"filter":            {`{"user_filter":"(uid=bob)"}`, "{username}"},
		"bad ca":            {`{"ca_pem":"not a cert"}`, "ca_pem"},
		"hours low":         {`{"session_hours":0}`, "session_hours"},
		"hours high":        {`{"session_hours":169}`, "session_hours must be between 1 and 168"},
		"no base":           {`{"enabled":true}`, "base_dn"},
		"no groups":         {`{"enabled":true,"base_dn":"dc=t"}`, "group_dn"},
		"unknown field":     {`{"bogus":1}`, "invalid JSON"},
	} {
		t.Run(name, func(t *testing.T) {
			e := newLoginEnv(t)
			w := e.admin("PUT", "/api/settings/ldap", tc.body)
			if w.Code != 400 || !strings.Contains(w.Body.String(), tc.msg) {
				t.Fatalf("%d %s", w.Code, w.Body)
			}
			if got := e.admin("GET", "/api/settings/ldap", "").Body.String(); !strings.Contains(got, `"enabled":false`) || !strings.Contains(got, `"base_dn":""`) {
				t.Fatalf("rejected input changed settings: %s", got)
			}
		})
	}
	e := newLoginEnv(t)
	if w := e.admin("PUT", "/api/settings/ldap", `{"url":"ldap://dc.test:389","start_tls":true,"insecure_skip_verify":true}`); w.Code != 200 {
		t.Fatalf("starttls: %d %s", w.Code, w.Body)
	}
	if w := e.admin("PUT", "/api/settings/ldap", `{"session_hours":168}`); w.Code != 200 {
		t.Fatalf("max session_hours 168: %d %s", w.Code, w.Body)
	}
}

func TestLDAPSettingsTestEndpoint(t *testing.T) {
	e := newLoginEnv(t)
	if w := e.admin("POST", "/api/settings/ldap/test", `{"username":"alice","password":"pw-alice"}`); w.Code != 400 {
		t.Fatalf("unconfigured = %d %s", w.Code, w.Body)
	}
	// works while login is still disabled
	if w := e.admin("PUT", "/api/settings/ldap", `{"url":"ldaps://dc.test:636","base_dn":"dc=test","admin_group_dn":"cn=a"}`); w.Code != 200 {
		t.Fatalf("save: %d %s", w.Code, w.Body)
	}
	w := e.admin("POST", "/api/settings/ldap/test", `{"username":"bob","password":"pw-bob"}`)
	var out struct {
		OK   bool      `json:"ok"`
		User auth.User `json:"user"`
	}
	_ = json.Unmarshal(w.Body.Bytes(), &out)
	if w.Code != 200 || !out.OK || out.User.Username != "bob" || out.User.Role != "viewer" {
		t.Fatalf("test ok: %d %s", w.Code, w.Body)
	}
	if w := e.admin("POST", "/api/settings/ldap/test", `{"username":"bob","password":"bad"}`); w.Code != 401 || !strings.Contains(w.Body.String(), `"error"`) {
		t.Fatalf("bad password: %d %s", w.Code, w.Body)
	}
	if w := e.admin("POST", "/api/settings/ldap/test", `{"username":"carol","password":"pw-carol"}`); w.Code != 403 {
		t.Fatalf("no group: %d %s", w.Code, w.Body)
	}
	e.dir.err = io.ErrUnexpectedEOF
	if w := e.admin("POST", "/api/settings/ldap/test", `{"username":"bob","password":"pw-bob"}`); w.Code != 502 || !strings.Contains(w.Body.String(), `"error"`) {
		t.Fatalf("directory down: %d %s", w.Code, w.Body)
	}
}

func TestIPThrottleNeedsTwentyFailuresAcrossUsers(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	const ip = "192.0.2.7:4000"
	for i := 0; i < 5; i++ {
		if w := e.call("POST", "/api/auth/login", loginBody(fmt.Sprintf("ghost%d", i), "bad"), "", ip); w.Code != 401 {
			t.Fatalf("attempt %d = %d", i, w.Code)
		}
	}
	if w := e.call("POST", "/api/auth/login", loginBody("bob", "pw-bob"), "", ip); w.Code != 200 {
		t.Fatalf("correct login after 5 distinct-user failures: %d %s", w.Code, w.Body)
	}
	for i := 5; i < 20; i++ {
		if w := e.call("POST", "/api/auth/login", loginBody(fmt.Sprintf("ghost%d", i), "bad"), "", ip); w.Code != 401 {
			t.Fatalf("attempt %d = %d", i, w.Code)
		}
	}
	if w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", ip); w.Code != 429 || w.Header().Get("Retry-After") == "" {
		t.Fatalf("after 20 failures: %d %s", w.Code, w.Body)
	}
}

// Only the lower bound is asserted: a wall-clock upper bound is flaky on
// loaded machines and proves nothing about the padding.
func TestUnknownUserAndBadPasswordFailTakeSamePaddedTime(t *testing.T) {
	const floor = 200 * time.Millisecond
	e := newLoginEnvDelay(t, floor)
	e.enable(t)
	for _, tc := range []struct{ name, body string }{
		{"unknown user", loginBody("nobody", "x")},
		{"bad password", loginBody("alice", "wrong")},
	} {
		start := time.Now()
		w := e.call("POST", "/api/auth/login", tc.body, "", "")
		took := time.Since(start)
		if w.Code != 401 {
			t.Fatalf("%s: %d", tc.name, w.Code)
		}
		if took < floor {
			t.Errorf("%s took %v, want at least %v", tc.name, took, floor)
		}
	}
}

func TestLoginDirectoryErrorsCountTowardIPThrottle(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	e.dir.err = errors.New("directory socket exploded")
	const ip = "198.51.100.9:4000"
	for i := 0; i < 20; i++ {
		w := e.call("POST", "/api/auth/login", loginBody(fmt.Sprintf("ghost%d", i), "bad"), "", ip)
		if w.Code != http.StatusBadGateway || strings.Contains(w.Body.String(), "exploded") {
			t.Fatalf("directory error %d: %d %s", i, w.Code, w.Body)
		}
	}
	calls := e.dir.callCount()
	w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", ip)
	if w.Code != http.StatusTooManyRequests || w.Header().Get("Retry-After") == "" {
		t.Fatalf("after 20 directory errors: %d %s, want 429", w.Code, w.Body)
	}
	if e.dir.callCount() != calls {
		t.Fatal("directory contacted while the IP was locked out")
	}
}

func TestLoginDirectoryErrorTakesFailureDelay(t *testing.T) {
	const floor = 200 * time.Millisecond
	e := newLoginEnvDelay(t, floor)
	e.enable(t)
	e.dir.err = errors.New("directory down")
	start := time.Now()
	w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", "198.51.100.10:4000")
	took := time.Since(start)
	if w.Code != http.StatusBadGateway {
		t.Fatalf("status = %d %s", w.Code, w.Body)
	}
	if took < floor {
		t.Fatalf("directory error took %v, want at least %v", took, floor)
	}
}

func TestLoginAmbiguousUserIs401CountedAndLoggedDistinctly(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	e.dir.ambiguous = 3
	for i := 0; i < 5; i++ {
		w := e.call("POST", "/api/auth/login", loginBody("bob", "pw-secret-bob"), "", "")
		if w.Code != 401 || !strings.Contains(w.Body.String(), `"invalid username or password"`) {
			t.Fatalf("attempt %d: %d %s", i, w.Code, w.Body)
		}
	}
	logs := e.logs.String()
	if !strings.Contains(logs, "ambiguous_user_match") || !strings.Contains(logs, "matches=3") {
		t.Fatalf("log lacks distinct reason/count: %s", logs)
	}
	if strings.Contains(logs, "pw-secret-bob") {
		t.Fatalf("password leaked in log: %s", logs)
	}
	if w := e.call("POST", "/api/auth/login", loginBody("bob", "pw-bob"), "", ""); w.Code != 429 {
		t.Fatalf("ambiguous failures must count toward the throttle: %d %s", w.Code, w.Body)
	}
}

func TestLDAPTestEndpointReportsAmbiguousUserFilter(t *testing.T) {
	e := newLoginEnv(t)
	if w := e.admin("PUT", "/api/settings/ldap", `{"url":"ldaps://dc.test:636","base_dn":"dc=test","admin_group_dn":"cn=a"}`); w.Code != 200 {
		t.Fatalf("save: %d %s", w.Code, w.Body)
	}
	e.dir.ambiguous = 2
	w := e.admin("POST", "/api/settings/ldap/test", `{"username":"bob","password":"pw-bob"}`)
	if w.Code != 400 || strings.TrimSpace(w.Body.String()) != `{"code":"ambiguous_user","error":"user filter matched more than one entry; check user_filter"}` {
		t.Fatalf("ambiguous test: %d %s", w.Code, w.Body)
	}
}
