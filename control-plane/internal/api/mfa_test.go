package api_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base32"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
)

type mfaStatusOut struct {
	Enrolled bool `json:"enrolled"`
	Pending  bool `json:"pending"`
}

type mfaEnrollOut struct {
	Secret        string   `json:"secret"`
	OTPAuthURI    string   `json:"otpauth_uri"`
	RecoveryCodes []string `json:"recovery_codes"`
}

func mfaLoginBody(user, pass, code string) string {
	b, _ := json.Marshal(map[string]string{"username": user, "password": pass, "code": code})
	return string(b)
}

func totpAt(t *testing.T, secret string, at time.Time) string {
	t.Helper()
	code, err := auth.TOTPCode(secret, at)
	if err != nil {
		t.Fatal(err)
	}
	return code
}

func enrollMFA(t *testing.T, e *loginEnv, token string) mfaEnrollOut {
	t.Helper()
	w := e.call("POST", "/api/auth/mfa/enroll", "", token, "")
	if w.Code != http.StatusOK {
		t.Fatalf("enroll = %d %s", w.Code, w.Body)
	}
	return decodeInto[mfaEnrollOut](t, w.Body.Bytes())
}

func mfaState(t *testing.T, e *loginEnv, token string) mfaStatusOut {
	t.Helper()
	w := e.call("GET", "/api/auth/mfa", "", token, "")
	if w.Code != http.StatusOK {
		t.Fatalf("mfa state = %d %s", w.Code, w.Body)
	}
	return decodeInto[mfaStatusOut](t, w.Body.Bytes())
}

func mfaCodeBody(code, password string) string {
	body, _ := json.Marshal(map[string]string{"code": code, "password": password})
	return string(body)
}

func confirmMFA(t *testing.T, e *loginEnv, token, code, password string) *httptest.ResponseRecorder {
	t.Helper()
	return e.call("POST", "/api/auth/mfa/confirm", mfaCodeBody(code, password), token, "")
}

func loginWithCode(t *testing.T, e *loginEnv, user, pass, code string) loginOut {
	t.Helper()
	w := e.call("POST", "/api/auth/login", mfaLoginBody(user, pass, code), "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("login %s with code = %d %s", user, w.Code, w.Body)
	}
	return decodeInto[loginOut](t, w.Body.Bytes())
}

func TestMFANonDirectorySessionForbidden(t *testing.T) {
	e := newLoginEnv(t)
	for _, tc := range []struct{ method, path, body string }{
		{"GET", "/api/auth/mfa", ""},
		{"POST", "/api/auth/mfa", ""},
		{"GET", "/api/auth/mfa/enroll", ""},
		{"POST", "/api/auth/mfa/enroll", ""},
		{"POST", "/api/auth/mfa/confirm", `{"code":"123456"}`},
		{"POST", "/api/auth/mfa/disable", `{"code":"123456"}`},
	} {
		w := e.admin(tc.method, tc.path, tc.body)
		if w.Code != http.StatusForbidden || strings.TrimSpace(w.Body.String()) != `{"error":"mfa requires a directory session"}` {
			t.Fatalf("admin token %s %s = %d %s, want 403 mfa requires a directory session", tc.method, tc.path, w.Code, w.Body)
		}
	}
	var tokenNames []string
	for _, scope := range []string{"read", "admin"} {
		body, _ := json.Marshal(map[string]string{"name": "ops-" + scope, "scope": scope})
		created := decodeInto[apiTokenOut](t, e.admin("POST", "/api/auth/tokens", string(body)).Body.Bytes())
		tokenNames = append(tokenNames, created.Token.Name)
		for _, tc := range []struct{ method, path, body string }{
			{"GET", "/api/auth/mfa", ""},
			{"POST", "/api/auth/mfa/enroll", ""},
		} {
			w := e.call(tc.method, tc.path, tc.body, created.Secret, "")
			if w.Code != http.StatusForbidden || strings.TrimSpace(w.Body.String()) != `{"error":"mfa requires a directory session"}` {
				t.Fatalf("api token %s %s %s = %d %s, want 403", scope, tc.method, tc.path, w.Code, w.Body)
			}
		}
	}
	key := bytes.Repeat([]byte{9}, 32)
	for _, name := range append(tokenNames, "admin") {
		if _, ok, err := e.st.GetMFAEnrollment(context.Background(), key, name); err != nil || ok {
			t.Fatalf("non-directory identity %q has mfa enrollment ok=%v err=%v", name, ok, err)
		}
	}
}

func TestMFAEnrollConfirmDisableLifecycle(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	tok := e.login(t, "alice", "pw-alice").Token

	if got := mfaState(t, e, tok); got.Enrolled || got.Pending {
		t.Fatalf("initial mfa state = %+v, want false/false", got)
	}
	if w := confirmMFA(t, e, tok, "123456", "pw-alice"); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"no pending enrollment"}` {
		t.Fatalf("confirm without pending = %d %s", w.Code, w.Body)
	}
	if w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody("123456", "pw-alice"), tok, ""); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"mfa is not enrolled"}` {
		t.Fatalf("disable not enrolled = %d %s", w.Code, w.Body)
	}

	out := enrollMFA(t, e, tok)
	if len(out.Secret) != 32 || strings.Contains(out.Secret, "=") {
		t.Fatalf("secret = %q, want 32 un-padded base32 chars", out.Secret)
	}
	for _, r := range out.Secret {
		if !((r >= 'A' && r <= 'Z') || (r >= '2' && r <= '7')) {
			t.Fatalf("secret %q has non base32 rune %q", out.Secret, r)
		}
	}
	if raw, err := base32.StdEncoding.WithPadding(base32.NoPadding).DecodeString(out.Secret); err != nil || len(raw) != 20 {
		t.Fatalf("secret decodes to %d bytes, err %v; want 20", len(raw), err)
	}
	if want := "otpauth://totp/SQL%20Audit:alice?secret=" + out.Secret + "&issuer=SQL%20Audit&algorithm=SHA1&digits=6&period=30"; out.OTPAuthURI != want {
		t.Fatalf("otpauth_uri = %q, want %q", out.OTPAuthURI, want)
	}
	if len(out.RecoveryCodes) != 10 {
		t.Fatalf("recovery codes = %d, want 10", len(out.RecoveryCodes))
	}
	seen := map[string]bool{}
	for _, code := range out.RecoveryCodes {
		if len(code) != 20 || seen[code] {
			t.Fatalf("recovery code %q invalid or duplicated", code)
		}
		seen[code] = true
		for _, r := range code {
			if !((r >= '0' && r <= '9') || (r >= 'A' && r <= 'F')) {
				t.Fatalf("recovery code %q has non uppercase hex rune %q", code, r)
			}
		}
	}
	// Enroll invalidated the session that requested it; pending MFA still lets
	// the password-only login through so the user can confirm.
	tok = e.login(t, "alice", "pw-alice").Token
	if got := mfaState(t, e, tok); !got.Pending || got.Enrolled {
		t.Fatalf("state after enroll = %+v, want pending true enrolled false", got)
	}

	if w := confirmMFA(t, e, tok, "abc123", "pw-alice"); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid code"}` {
		t.Fatalf("confirm bad code = %d %s", w.Code, w.Body)
	}
	if got := mfaState(t, e, tok); !got.Pending || got.Enrolled {
		t.Fatalf("rejected confirm changed state: %+v", got)
	}
	code := totpAt(t, out.Secret, *e.clock)
	if w := confirmMFA(t, e, tok, code, "pw-alice"); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"enrolled":true}` {
		t.Fatalf("confirm = %d %s", w.Code, w.Body)
	}
	// Confirm invalidated every session; a fresh login needs the TOTP code.
	e.advance(30 * time.Second)
	code = totpAt(t, out.Secret, *e.clock)
	tok = loginWithCode(t, e, "alice", "pw-alice", code).Token
	if got := mfaState(t, e, tok); !got.Enrolled || got.Pending {
		t.Fatalf("state after confirm = %+v, want enrolled true pending false", got)
	}
	if w := confirmMFA(t, e, tok, code, "pw-alice"); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"no pending enrollment"}` {
		t.Fatalf("confirm confirmed = %d %s", w.Code, w.Body)
	}
	if w := e.call("POST", "/api/auth/mfa/enroll", "", tok, ""); w.Code != http.StatusConflict || strings.TrimSpace(w.Body.String()) != `{"error":"mfa is already enrolled"}` {
		t.Fatalf("enroll already enrolled = %d %s", w.Code, w.Body)
	}
	if w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody("abc123", "pw-alice"), tok, ""); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid code"}` {
		t.Fatalf("disable bad code = %d %s", w.Code, w.Body)
	}
	if got := mfaState(t, e, tok); !got.Enrolled || got.Pending {
		t.Fatalf("rejected disable changed state: %+v", got)
	}
	// The login consumed the current step, so use the next one.
	e.advance(30 * time.Second)
	nextCode := totpAt(t, out.Secret, *e.clock)
	if w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody(nextCode, "pw-alice"), tok, ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"enrolled":false}` {
		t.Fatalf("disable = %d %s", w.Code, w.Body)
	}
	tok = e.login(t, "alice", "pw-alice").Token
	if got := mfaState(t, e, tok); got.Enrolled || got.Pending {
		t.Fatalf("state after disable = %+v, want false/false", got)
	}
	if w := confirmMFA(t, e, tok, nextCode, "pw-alice"); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"no pending enrollment"}` {
		t.Fatalf("confirm after disable = %d %s", w.Code, w.Body)
	}
}

func TestMFAReauthRequiresPasswordAndThrottles(t *testing.T) {
	t.Run("confirm requires the account password", func(t *testing.T) {
		e := newLoginEnv(t)
		e.enable(t)
		tok := e.login(t, "alice", "pw-alice").Token
		out := enrollMFA(t, e, tok)
		tok = e.login(t, "alice", "pw-alice").Token
		code := totpAt(t, out.Secret, *e.clock)
		for _, password := range []string{"", "wrong"} {
			w := confirmMFA(t, e, tok, code, password)
			if w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"invalid username or password"}` {
				t.Fatalf("confirm password %q = %d %s, want 401", password, w.Code, w.Body)
			}
			if got := mfaState(t, e, tok); !got.Pending || got.Enrolled {
				t.Fatalf("rejected password changed state: %+v", got)
			}
		}
		if w := confirmMFA(t, e, tok, "abc123", "pw-alice"); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid code"}` {
			t.Fatalf("confirm bad code = %d %s", w.Code, w.Body)
		}
		if w := confirmMFA(t, e, tok, code, "pw-alice"); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"enrolled":true}` {
			t.Fatalf("confirm valid = %d %s", w.Code, w.Body)
		}

		e.advance(30 * time.Second)
		code = totpAt(t, out.Secret, *e.clock)
		tok = loginWithCode(t, e, "alice", "pw-alice", code).Token
		e.advance(30 * time.Second)
		nextCode := totpAt(t, out.Secret, *e.clock)
		for _, password := range []string{"", "wrong"} {
			w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody(nextCode, password), tok, "")
			if w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"invalid username or password"}` {
				t.Fatalf("disable password %q = %d %s, want 401", password, w.Code, w.Body)
			}
			if got := mfaState(t, e, tok); !got.Enrolled {
				t.Fatalf("rejected password changed state: %+v", got)
			}
		}
		if w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody(nextCode, "pw-alice"), tok, ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"enrolled":false}` {
			t.Fatalf("disable valid = %d %s", w.Code, w.Body)
		}
	})

	t.Run("repeated bad codes lock confirm and disable", func(t *testing.T) {
		e := newLoginEnv(t)
		e.enable(t)
		tok := e.login(t, "alice", "pw-alice").Token
		out := enrollMFA(t, e, tok)
		tok = e.login(t, "alice", "pw-alice").Token
		for i := 0; i < auth.ThrottleUserMaxFailures; i++ {
			if w := confirmMFA(t, e, tok, "abc123", "pw-alice"); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid code"}` {
				t.Fatalf("confirm bad code %d = %d %s", i, w.Code, w.Body)
			}
		}
		calls := e.dir.callCount()
		code := totpAt(t, out.Secret, *e.clock)
		w := e.call("POST", "/api/auth/mfa/confirm", mfaCodeBody(code, "pw-alice"), tok, "198.51.100.20:5000")
		if w.Code != http.StatusTooManyRequests || w.Header().Get("Retry-After") == "" {
			t.Fatalf("locked confirm = %d %s retry=%q, want 429", w.Code, w.Body, w.Header().Get("Retry-After"))
		}
		if e.dir.callCount() != calls {
			t.Fatal("directory contacted while confirm is locked out")
		}
		if got := mfaState(t, e, tok); !got.Pending || got.Enrolled {
			t.Fatalf("locked confirm changed state: %+v", got)
		}

		e.advance(5*time.Minute + time.Second)
		code = totpAt(t, out.Secret, *e.clock)
		if w := confirmMFA(t, e, tok, code, "pw-alice"); w.Code != http.StatusOK {
			t.Fatalf("confirm after lockout expiry = %d %s", w.Code, w.Body)
		}
		e.advance(30 * time.Second)
		code = totpAt(t, out.Secret, *e.clock)
		tok = loginWithCode(t, e, "alice", "pw-alice", code).Token
		e.advance(30 * time.Second)
		for i := 0; i < auth.ThrottleUserMaxFailures; i++ {
			if w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody("abc123", "pw-alice"), tok, ""); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid code"}` {
				t.Fatalf("disable bad code %d = %d %s", i, w.Code, w.Body)
			}
		}
		calls = e.dir.callCount()
		nextCode := totpAt(t, out.Secret, *e.clock)
		w = e.call("POST", "/api/auth/mfa/disable", mfaCodeBody(nextCode, "pw-alice"), tok, "198.51.100.21:5000")
		if w.Code != http.StatusTooManyRequests || w.Header().Get("Retry-After") == "" {
			t.Fatalf("locked disable = %d %s retry=%q, want 429", w.Code, w.Body, w.Header().Get("Retry-After"))
		}
		if e.dir.callCount() != calls {
			t.Fatal("directory contacted while disable is locked out")
		}
		if got := mfaState(t, e, tok); !got.Enrolled || got.Pending {
			t.Fatalf("locked disable changed state: %+v", got)
		}
		e.advance(5*time.Minute + time.Second)
		nextCode = totpAt(t, out.Secret, *e.clock)
		if w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody(nextCode, "pw-alice"), tok, ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"enrolled":false}` {
			t.Fatalf("disable after lockout expiry = %d %s", w.Code, w.Body)
		}
	})
}

func TestMFAEnrollResponseIsNotCacheable(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	tok := e.login(t, "alice", "pw-alice").Token
	w := e.call("POST", "/api/auth/mfa/enroll", "", tok, "")
	if w.Code != http.StatusOK {
		t.Fatalf("enroll = %d %s", w.Code, w.Body)
	}
	if got := w.Header().Get("Cache-Control"); got != "no-store" {
		t.Fatalf("enroll Cache-Control = %q, want no-store", got)
	}
}

func TestMFAEnrollPendingRegeneratesForViewer(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	tok := e.login(t, "bob", "pw-bob").Token // viewer may enroll
	first := enrollMFA(t, e, tok)
	tok = e.login(t, "bob", "pw-bob").Token
	if got := mfaState(t, e, tok); !got.Pending {
		t.Fatalf("state after first enroll = %+v, want pending", got)
	}
	second := enrollMFA(t, e, tok)
	tok = e.login(t, "bob", "pw-bob").Token
	if second.Secret == first.Secret || strings.Join(second.RecoveryCodes, ",") == strings.Join(first.RecoveryCodes, ",") {
		t.Fatal("pending re-enroll did not regenerate secret and recovery codes")
	}
	firstCode := totpAt(t, first.Secret, *e.clock)
	if w := confirmMFA(t, e, tok, firstCode, "pw-bob"); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid code"}` {
		t.Fatalf("confirm with replaced secret = %d %s", w.Code, w.Body)
	}
	secondCode := totpAt(t, second.Secret, *e.clock)
	if w := confirmMFA(t, e, tok, secondCode, "pw-bob"); w.Code != http.StatusOK {
		t.Fatalf("confirm regenerated secret = %d %s", w.Code, w.Body)
	}
	e.advance(30 * time.Second)
	tok = loginWithCode(t, e, "bob", "pw-bob", totpAt(t, second.Secret, *e.clock)).Token
	if got := mfaState(t, e, tok); !got.Enrolled || got.Pending {
		t.Fatalf("final state = %+v, want enrolled", got)
	}
}

func TestMFASessionInvalidation(t *testing.T) {
	t.Run("enroll invalidates every session of the user", func(t *testing.T) {
		e := newLoginEnv(t)
		e.enable(t)
		alice1 := e.login(t, "alice", "pw-alice").Token
		alice2 := e.login(t, "alice", "pw-alice").Token
		bob := e.login(t, "bob", "pw-bob").Token
		enrollMFA(t, e, alice1)
		for _, tok := range []string{alice1, alice2} {
			if w := e.call("GET", "/api/auth/me", "", tok, ""); w.Code != http.StatusUnauthorized {
				t.Fatalf("alice session after enroll = %d %s, want 401", w.Code, w.Body)
			}
		}
		if w := e.call("GET", "/api/auth/me", "", bob, ""); w.Code != http.StatusOK {
			t.Fatalf("bob session affected by alice enroll = %d %s", w.Code, w.Body)
		}
	})

	t.Run("confirm invalidates every session of the user", func(t *testing.T) {
		e := newLoginEnv(t)
		e.enable(t)
		tok := e.login(t, "alice", "pw-alice").Token
		out := enrollMFA(t, e, tok)
		alice1 := e.login(t, "alice", "pw-alice").Token
		alice2 := e.login(t, "alice", "pw-alice").Token
		bob := e.login(t, "bob", "pw-bob").Token
		if w := confirmMFA(t, e, alice1, totpAt(t, out.Secret, *e.clock), "pw-alice"); w.Code != http.StatusOK {
			t.Fatalf("confirm = %d %s", w.Code, w.Body)
		}
		for _, tok := range []string{tok, alice1, alice2} {
			if w := e.call("GET", "/api/auth/me", "", tok, ""); w.Code != http.StatusUnauthorized {
				t.Fatalf("alice session after confirm = %d %s, want 401", w.Code, w.Body)
			}
		}
		if w := e.call("GET", "/api/auth/me", "", bob, ""); w.Code != http.StatusOK {
			t.Fatalf("bob session affected by alice confirm = %d %s", w.Code, w.Body)
		}
	})

	t.Run("disable invalidates every session of the user", func(t *testing.T) {
		e := newLoginEnv(t)
		e.enable(t)
		tok := e.login(t, "alice", "pw-alice").Token
		out := enrollMFA(t, e, tok)
		pending := e.login(t, "alice", "pw-alice").Token
		if w := confirmMFA(t, e, pending, totpAt(t, out.Secret, *e.clock), "pw-alice"); w.Code != http.StatusOK {
			t.Fatalf("confirm = %d %s", w.Code, w.Body)
		}
		e.advance(30 * time.Second)
		alice1 := loginWithCode(t, e, "alice", "pw-alice", totpAt(t, out.Secret, *e.clock)).Token
		alice2 := loginWithCode(t, e, "alice", "pw-alice", out.RecoveryCodes[0]).Token
		bob := e.login(t, "bob", "pw-bob").Token
		e.advance(30 * time.Second)
		w := e.call("POST", "/api/auth/mfa/disable", mfaCodeBody(totpAt(t, out.Secret, *e.clock), "pw-alice"), alice1, "")
		if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"enrolled":false}` {
			t.Fatalf("disable = %d %s", w.Code, w.Body)
		}
		for _, tok := range []string{tok, pending, alice1, alice2} {
			if w := e.call("GET", "/api/auth/me", "", tok, ""); w.Code != http.StatusUnauthorized {
				t.Fatalf("alice session after disable = %d %s, want 401", w.Code, w.Body)
			}
		}
		if w := e.call("GET", "/api/auth/me", "", bob, ""); w.Code != http.StatusOK {
			t.Fatalf("bob session affected by alice disable = %d %s", w.Code, w.Body)
		}
	})
}

func TestMFAConfirmDisableBodyAndMethods(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	tok := e.login(t, "alice", "pw-alice").Token
	for _, path := range []string{"/api/auth/mfa/confirm", "/api/auth/mfa/disable"} {
		r := httptest.NewRequest(http.MethodPost, path, strings.NewReader(`{"code":"123456"}`))
		r.Host = "127.0.0.1:8080"
		r.Header.Set("Content-Type", "text/plain")
		r.Header.Set("Authorization", "Bearer "+tok)
		w := httptest.NewRecorder()
		e.h.ServeHTTP(w, r)
		if w.Code != http.StatusUnsupportedMediaType || strings.TrimSpace(w.Body.String()) != `{"error":"content type must be application/json"}` {
			t.Fatalf("%s wrong content type = %d %s", path, w.Code, w.Body)
		}
		if w := e.call("POST", path, `{"code":"123456","extra":1}`, tok, ""); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid JSON body"}` {
			t.Fatalf("%s unknown field = %d %s", path, w.Code, w.Body)
		}
		if w := e.call("POST", path, `{"code":`, tok, ""); w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"invalid JSON body"}` {
			t.Fatalf("%s invalid JSON = %d %s", path, w.Code, w.Body)
		}
	}
	if w := e.call("GET", "/api/auth/mfa/enroll", "", tok, ""); w.Code != http.StatusMethodNotAllowed || w.Header().Get("Allow") != http.MethodPost {
		t.Fatalf("GET enroll = %d %s allow=%q", w.Code, w.Body, w.Header().Get("Allow"))
	}
	if w := e.call("POST", "/api/auth/mfa", "", tok, ""); w.Code != http.StatusMethodNotAllowed || w.Header().Get("Allow") != http.MethodGet {
		t.Fatalf("POST mfa = %d %s allow=%q", w.Code, w.Body, w.Header().Get("Allow"))
	}
}

func TestLoginWithMFARequiredInvalidValidAndRecovery(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	ctx := context.Background()
	key := bytes.Repeat([]byte{9}, 32)
	tok := e.login(t, "alice", "pw-alice").Token
	out := enrollMFA(t, e, tok)
	tok = e.login(t, "alice", "pw-alice").Token
	confirmCode := totpAt(t, out.Secret, *e.clock)
	if w := confirmMFA(t, e, tok, confirmCode, "pw-alice"); w.Code != http.StatusOK {
		t.Fatalf("confirm = %d %s", w.Code, w.Body)
	}
	sessionCount := func() int {
		t.Helper()
		list, err := e.st.ListSessions(ctx)
		if err != nil {
			t.Fatal(err)
		}
		return len(list)
	}

	before := sessionCount()
	w := e.call("POST", "/api/auth/login", loginBody("alice", "pw-alice"), "", "")
	if w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"mfa_required"}` {
		t.Fatalf("login without code = %d %s", w.Code, w.Body)
	}
	if sessionCount() != before {
		t.Fatal("mfa_required created a session")
	}

	w = e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", "abc123"), "", "")
	if w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"mfa_invalid"}` {
		t.Fatalf("login bad code = %d %s", w.Code, w.Body)
	}
	if sessionCount() != before {
		t.Fatal("mfa_invalid created a session")
	}

	e.advance(10 * time.Minute)
	expired := totpAt(t, out.Secret, e.clock.Add(-60*time.Second))
	w = e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", expired), "", "")
	if w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"mfa_invalid"}` {
		t.Fatalf("login expired window code = %d %s", w.Code, w.Body)
	}

	valid := totpAt(t, out.Secret, *e.clock)
	w = e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", valid), "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("login valid code = %d %s", w.Code, w.Body)
	}
	login := decodeInto[loginOut](t, w.Body.Bytes())
	if login.User.Username != "alice" || login.User.DisplayName != "Alice Admin" || login.User.Role != auth.RoleAdmin || len(login.Token) != 43 {
		t.Fatalf("login response = %+v", login)
	}
	before = sessionCount()
	w = e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", valid), "", "")
	if w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"mfa_invalid"}` {
		t.Fatalf("login replayed step = %d %s", w.Code, w.Body)
	}
	if sessionCount() != before {
		t.Fatal("replayed code created a session")
	}

	e.advance(30 * time.Second)
	next := totpAt(t, out.Secret, *e.clock)
	if w := e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", next), "", ""); w.Code != http.StatusOK {
		t.Fatalf("login next step = %d %s", w.Code, w.Body)
	}

	rec := out.RecoveryCodes[0]
	w = e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", "  "+strings.ToLower(rec)+"  "), "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("login recovery code = %d %s", w.Code, w.Body)
	}
	w = e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", rec), "", "")
	if w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"mfa_invalid"}` {
		t.Fatalf("login reused recovery code = %d %s", w.Code, w.Body)
	}
	if w := e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", out.RecoveryCodes[1]), "", ""); w.Code != http.StatusOK {
		t.Fatalf("login second recovery code = %d %s", w.Code, w.Body)
	}
	enrollment, ok, err := e.st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || !ok || len(enrollment.RecoveryHashes) != 8 {
		t.Fatalf("enrollment after two recovery codes = %+v ok=%v err=%v", enrollment, ok, err)
	}
	for _, used := range []string{auth.HashRecoveryCode(key, rec), auth.HashRecoveryCode(key, out.RecoveryCodes[1])} {
		for _, h := range enrollment.RecoveryHashes {
			if h == used {
				t.Fatalf("consumed recovery hash %q still stored", used)
			}
		}
	}

	logs := e.logs.String()
	for _, want := range []string{"mfa_required", "mfa_invalid"} {
		if !strings.Contains(logs, want) {
			t.Errorf("logs missing %q", want)
		}
	}
	if strings.Contains(logs, out.Secret) {
		t.Fatal("logs leaked TOTP secret")
	}
	for _, code := range out.RecoveryCodes {
		if strings.Contains(logs, code) || strings.Contains(logs, strings.ToLower(code)) {
			t.Fatalf("logs leaked recovery code %q", code)
		}
	}
}

func TestLoginWithLegacyRecoveryCodeVerifiesOnceAndUpgrades(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	ctx := context.Background()
	key := bytes.Repeat([]byte{9}, 32)
	secret, err := auth.GenerateTOTPSecret()
	if err != nil {
		t.Fatal(err)
	}
	const legacyCode1, legacyCode2 = "A1B2C3D4E5", "0F1E2D3C4B"
	legacy := func(code string) string {
		sum := sha256.Sum256([]byte(code))
		return hex.EncodeToString(sum[:])
	}
	if err := e.st.CreateMFAEnrollment(ctx, key, "alice", secret, []string{legacy(legacyCode1), legacy(legacyCode2)}, *e.clock); err != nil {
		t.Fatal(err)
	}
	if ok, err := e.st.ConfirmMFAEnrollment(ctx, "alice", *e.clock, 10); err != nil || !ok {
		t.Fatalf("confirm = %v, %v", ok, err)
	}
	if w := e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", strings.ToLower(legacyCode1)), "", ""); w.Code != http.StatusOK {
		t.Fatalf("legacy recovery login = %d %s", w.Code, w.Body)
	}
	if w := e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", legacyCode1), "", ""); w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"mfa_invalid"}` {
		t.Fatalf("legacy recovery reuse = %d %s", w.Code, w.Body)
	}
	enrollment, ok, err := e.st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || !ok || len(enrollment.RecoveryHashes) != 1 {
		t.Fatalf("after legacy login = %+v ok=%v err=%v", enrollment, ok, err)
	}
	if auth.IsLegacyRecoveryHash(enrollment.RecoveryHashes[0]) {
		t.Fatalf("remaining recovery hash %q was not upgraded", enrollment.RecoveryHashes[0])
	}
	if w := e.call("POST", "/api/auth/login", mfaLoginBody("alice", "pw-alice", legacyCode2), "", ""); w.Code != http.StatusOK {
		t.Fatalf("second legacy code after upgrade = %d %s", w.Code, w.Body)
	}
	enrollment, _, err = e.st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || len(enrollment.RecoveryHashes) != 0 {
		t.Fatalf("hashes after both legacy codes = %+v err=%v", enrollment.RecoveryHashes, err)
	}
}

func TestLoginWithoutConfirmedMFAIgnoresCode(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	// No enrollment: login remains unchanged with and without a code field.
	for _, body := range []string{loginBody("bob", "pw-bob"), mfaLoginBody("bob", "pw-bob", "anything")} {
		w := e.call("POST", "/api/auth/login", body, "", "")
		if w.Code != http.StatusOK {
			t.Fatalf("login without enrollment %s = %d %s", body, w.Code, w.Body)
		}
		out := decodeInto[loginOut](t, w.Body.Bytes())
		if out.User.Username != "bob" || out.User.Role != auth.RoleViewer {
			t.Fatalf("login response = %+v", out)
		}
	}
	// Pending enrollment is not enforced at login.
	tok := e.login(t, "bob", "pw-bob").Token
	enrollMFA(t, e, tok)
	var pendingTok string
	for _, body := range []string{loginBody("bob", "pw-bob"), mfaLoginBody("bob", "pw-bob", "not-a-code")} {
		w := e.call("POST", "/api/auth/login", body, "", "")
		if w.Code != http.StatusOK {
			t.Fatalf("login with pending enrollment %s = %d %s", body, w.Code, w.Body)
		}
		pendingTok = decodeInto[loginOut](t, w.Body.Bytes()).Token
	}
	if got := mfaState(t, e, pendingTok); !got.Pending || got.Enrolled {
		t.Fatalf("pending state changed by logins: %+v", got)
	}
}
