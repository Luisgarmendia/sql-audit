package api_test

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
)

type apiTokenMeta struct {
	ID         string  `json:"id"`
	Name       string  `json:"name"`
	Scope      string  `json:"scope"`
	CreatedAt  string  `json:"created_at"`
	ExpiresAt  *string `json:"expires_at"`
	RevokedAt  *string `json:"revoked_at"`
	LastUsedAt *string `json:"last_used_at"`
}

type apiTokenOut struct {
	Token  apiTokenMeta `json:"token"`
	Secret string       `json:"secret"`
}

type apiTokenListOut struct {
	Tokens []apiTokenMeta `json:"tokens"`
}

type sessionOut struct {
	ID          string `json:"id"`
	Username    string `json:"username"`
	DisplayName string `json:"display_name"`
	Role        string `json:"role"`
	CreatedAt   string `json:"created_at"`
	ExpiresAt   string `json:"expires_at"`
	LastSeenAt  string `json:"last_seen_at"`
	Current     bool   `json:"current"`
}

type sessionsOut struct {
	Sessions []sessionOut `json:"sessions"`
}

type auditEntryOut struct {
	ID     int64  `json:"id"`
	At     string `json:"at"`
	Actor  string `json:"actor"`
	Method string `json:"method"`
	Path   string `json:"path"`
	Status int    `json:"status"`
}

type auditListOut struct {
	Entries []auditEntryOut `json:"entries"`
	HasMore bool            `json:"has_more"`
}

func sessionIDForTest(tokenHash string) string {
	sum := sha256.Sum256([]byte(tokenHash))
	return hex.EncodeToString(sum[:])[:16]
}

func decodeInto[T any](t *testing.T, raw []byte) T {
	t.Helper()
	var out T
	if err := json.Unmarshal(raw, &out); err != nil {
		t.Fatalf("decode %s: %v", raw, err)
	}
	return out
}

func TestAPITokensValidationAndCreate(t *testing.T) {
	t.Run("rejects invalid input without creating tokens", func(t *testing.T) {
		e := newLoginEnv(t)
		longName := strings.Repeat("ñ", 101)
		longBody, _ := json.Marshal(map[string]string{"name": longName, "scope": "read"})
		cases := []struct {
			name, body, msg string
		}{
			{"missing name", `{"scope":"read"}`, "name is required"},
			{"blank name", `{"name":"   ","scope":"read"}`, "name is required"},
			{"long name", string(longBody), "name must be at most 100 characters"},
			{"missing scope", `{"name":"reporting"}`, "scope must be read or admin"},
			{"bad scope", `{"name":"reporting","scope":"write"}`, "scope must be read or admin"},
			{"bad expiry format", `{"name":"reporting","scope":"read","expires_at":"tomorrow"}`, "expires_at must be a future RFC3339 timestamp"},
			{"past expiry", `{"name":"reporting","scope":"read","expires_at":"2020-01-01T00:00:00Z"}`, "expires_at must be a future RFC3339 timestamp"},
			{"expiry equal to now", `{"name":"reporting","scope":"read","expires_at":"2026-05-01T09:00:00Z"}`, "expires_at must be a future RFC3339 timestamp"},
			{"unknown field", `{"name":"reporting","scope":"read","extra":1}`, "invalid JSON body"},
		}
		for _, tc := range cases {
			t.Run(tc.name, func(t *testing.T) {
				w := e.admin("POST", "/api/auth/tokens", tc.body)
				if w.Code != http.StatusBadRequest {
					t.Fatalf("status = %d, want 400; body %s", w.Code, w.Body)
				}
				body := decodeInto[map[string]any](t, w.Body.Bytes())
				if body["error"] != tc.msg {
					t.Fatalf("error = %#v, want %q", body["error"], tc.msg)
				}
			})
		}
		if w := e.admin("GET", "/api/auth/tokens", ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"tokens":[]}` {
			t.Fatalf("tokens after rejected creates = %d %s, want empty list", w.Code, w.Body)
		}
	})

	t.Run("requires application/json", func(t *testing.T) {
		e := newLoginEnv(t)
		r := httptest.NewRequest(http.MethodPost, "/api/auth/tokens", strings.NewReader(`{"name":"reporting","scope":"read"}`))
		r.Host = "127.0.0.1:8080"
		r.Header.Set("Authorization", "Bearer "+testAdminToken)
		w := httptest.NewRecorder()
		e.h.ServeHTTP(w, r)
		if w.Code != http.StatusUnsupportedMediaType || strings.TrimSpace(w.Body.String()) != `{"error":"content type must be application/json"}` {
			t.Fatalf("status = %d body = %s, want 415", w.Code, w.Body)
		}
	})

	t.Run("creates trimmed metadata and one-time secret", func(t *testing.T) {
		e := newLoginEnv(t)
		w := e.admin("POST", "/api/auth/tokens", `{"name":"  reporting  ","scope":"read"}`)
		if w.Code != http.StatusCreated {
			t.Fatalf("status = %d, want 201; body %s", w.Code, w.Body)
		}
		out := decodeInto[apiTokenOut](t, w.Body.Bytes())
		if !regexp.MustCompile(`^[0-9a-f]{16}$`).MatchString(out.Token.ID) {
			t.Fatalf("id = %q, want 16 lowercase hex", out.Token.ID)
		}
		if out.Token.Name != "reporting" || out.Token.Scope != "read" || out.Token.CreatedAt != "2026-05-01T09:00:00Z" ||
			out.Token.ExpiresAt != nil || out.Token.RevokedAt != nil || out.Token.LastUsedAt != nil {
			t.Fatalf("token metadata = %+v", out.Token)
		}
		if !strings.HasPrefix(out.Secret, "sqlaudit_pat_") || len(out.Secret) != len("sqlaudit_pat_")+43 ||
			!regexp.MustCompile(`^sqlaudit_pat_[A-Za-z0-9_-]{43}$`).MatchString(out.Secret) {
			t.Fatalf("secret = %q, want sqlaudit_pat_ + 43 base64url chars", out.Secret)
		}
		stored, err := e.st.APITokenByHash(context.Background(), auth.HashToken(out.Secret))
		if err != nil || stored.ID != out.Token.ID || stored.TokenHash != auth.HashToken(out.Secret) ||
			strings.Contains(stored.TokenHash, out.Secret) || stored.CreatedBy != "token de administrador" {
			t.Fatalf("stored token = %+v, %v; want id %s and hashed secret", stored, err, out.Token.ID)
		}
		// The metadata object has exactly the contract keys, never a hash or secret.
		var raw struct {
			Token  map[string]any `json:"token"`
			Secret string         `json:"secret"`
		}
		if err := json.Unmarshal(w.Body.Bytes(), &raw); err != nil {
			t.Fatal(err)
		}
		wantKeys := []string{"id", "name", "scope", "created_at", "expires_at", "revoked_at", "last_used_at"}
		if len(raw.Token) != len(wantKeys) {
			t.Fatalf("metadata keys = %v, want %v", raw.Token, wantKeys)
		}
		for _, k := range wantKeys {
			if _, ok := raw.Token[k]; !ok {
				t.Fatalf("metadata missing key %q: %v", k, raw.Token)
			}
		}
		list := e.admin("GET", "/api/auth/tokens", "")
		if list.Code != http.StatusOK {
			t.Fatalf("list status = %d body %s", list.Code, list.Body)
		}
		if strings.Contains(list.Body.String(), out.Secret) || strings.Contains(list.Body.String(), auth.HashToken(out.Secret)) {
			t.Fatalf("list leaked secret or hash: %s", list.Body)
		}
		if got := decodeInto[apiTokenListOut](t, list.Body.Bytes()); len(got.Tokens) != 1 || got.Tokens[0] != out.Token {
			t.Fatalf("list tokens = %+v, want [%+v]", got.Tokens, out.Token)
		}
		for _, secret := range []string{out.Secret} {
			if strings.Contains(e.logs.String(), secret) {
				t.Fatal("secret leaked into logs")
			}
		}
	})
}

func TestAPITokenSecretResponsesAreNotCacheable(t *testing.T) {
	e := newLoginEnv(t)
	created := e.admin("POST", "/api/auth/tokens", `{"name":"reporting","scope":"read"}`)
	if created.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", created.Code, created.Body)
	}
	if got := created.Header().Get("Cache-Control"); got != "no-store" {
		t.Fatalf("create Cache-Control = %q, want no-store", got)
	}
	out := decodeInto[apiTokenOut](t, created.Body.Bytes())
	rotated := e.admin("POST", "/api/auth/tokens/"+out.Token.ID+"/rotate", "")
	if rotated.Code != http.StatusOK {
		t.Fatalf("rotate = %d %s", rotated.Code, rotated.Body)
	}
	if got := rotated.Header().Get("Cache-Control"); got != "no-store" {
		t.Fatalf("rotate Cache-Control = %q, want no-store", got)
	}
	if decodeInto[apiTokenOut](t, rotated.Body.Bytes()).Secret == "" {
		t.Fatal("rotate response has no secret")
	}
}

func TestAPITokensLifecycleScopesExpiryAndTouch(t *testing.T) {
	e := newLoginEnv(t)
	var secrets []string
	recordSecret := func(s string) { secrets = append(secrets, s) }

	readOut := decodeInto[apiTokenOut](t, e.admin("POST", "/api/auth/tokens", `{"name":"reporting","scope":"read"}`).Body.Bytes())
	recordSecret(readOut.Secret)

	// read token can perform read requests and reports its principal.
	if w := e.call("GET", "/api/events", "", readOut.Secret, ""); w.Code != http.StatusOK {
		t.Fatalf("read token events = %d %s", w.Code, w.Body)
	}
	me := decodeInto[meOut](t, e.call("GET", "/api/auth/me", "", readOut.Secret, "").Body.Bytes())
	if me.User.Username != "reporting" || me.User.DisplayName != "reporting" || me.User.Role != "viewer" ||
		me.Method != "api_token" || me.ExpiresAt != nil {
		t.Fatalf("read token me = %+v", me)
	}
	// read token cannot perform admin mutations or admin reads.
	for _, tc := range []struct{ method, path, body string }{
		{"POST", "/api/instances", `{}`},
		{"POST", "/api/auth/tokens", `{"name":"nope","scope":"read"}`},
		{"DELETE", "/api/auth/tokens/" + readOut.Token.ID, ""},
		{"GET", "/api/auth/tokens", ""},
	} {
		w := e.call(tc.method, tc.path, tc.body, readOut.Secret, "")
		if w.Code != http.StatusForbidden || strings.TrimSpace(w.Body.String()) != `{"error":"forbidden"}` {
			t.Fatalf("read token %s %s = %d %s, want 403", tc.method, tc.path, w.Code, w.Body)
		}
	}

	// last_used_at is throttled to one write per minute.
	if got := decodeInto[apiTokenListOut](t, e.admin("GET", "/api/auth/tokens", "").Body.Bytes()); len(got.Tokens) != 1 ||
		got.Tokens[0].LastUsedAt == nil || *got.Tokens[0].LastUsedAt != "2026-05-01T09:00:00Z" {
		t.Fatalf("last_used_at after first use = %+v", got.Tokens)
	}
	e.advance(30 * time.Second)
	if w := e.call("GET", "/api/events", "", readOut.Secret, ""); w.Code != http.StatusOK {
		t.Fatalf("throttled use = %d %s", w.Code, w.Body)
	}
	if got := decodeInto[apiTokenListOut](t, e.admin("GET", "/api/auth/tokens", "").Body.Bytes()); *got.Tokens[0].LastUsedAt != "2026-05-01T09:00:00Z" {
		t.Fatalf("last_used_at changed within throttle window: %v", *got.Tokens[0].LastUsedAt)
	}
	e.advance(31 * time.Second)
	if w := e.call("GET", "/api/events", "", readOut.Secret, ""); w.Code != http.StatusOK {
		t.Fatalf("use after throttle = %d %s", w.Code, w.Body)
	}
	if got := decodeInto[apiTokenListOut](t, e.admin("GET", "/api/auth/tokens", "").Body.Bytes()); *got.Tokens[0].LastUsedAt != "2026-05-01T09:01:01Z" {
		t.Fatalf("last_used_at after throttle window = %v, want 2026-05-01T09:01:01Z", *got.Tokens[0].LastUsedAt)
	}

	// Admin-scoped API token has admin role, expiry in /me, and can mutate.
	adminCreate := e.admin("POST", "/api/auth/tokens", `{"name":"ops-admin","scope":"admin","expires_at":"2026-05-01T11:01:01Z"}`)
	if adminCreate.Code != http.StatusCreated {
		t.Fatalf("create admin token = %d %s", adminCreate.Code, adminCreate.Body)
	}
	adminOut := decodeInto[apiTokenOut](t, adminCreate.Body.Bytes())
	recordSecret(adminOut.Secret)
	if adminOut.Token.ExpiresAt == nil || *adminOut.Token.ExpiresAt != "2026-05-01T11:01:01Z" {
		t.Fatalf("admin token expires_at = %v", adminOut.Token.ExpiresAt)
	}
	adminMe := decodeInto[meOut](t, e.call("GET", "/api/auth/me", "", adminOut.Secret, "").Body.Bytes())
	if adminMe.User.Username != "ops-admin" || adminMe.User.DisplayName != "ops-admin" || adminMe.User.Role != "admin" ||
		adminMe.Method != "api_token" || adminMe.ExpiresAt == nil || *adminMe.ExpiresAt != "2026-05-01T11:01:01Z" {
		t.Fatalf("admin api token me = %+v", adminMe)
	}
	byAdminToken := e.call("POST", "/api/auth/tokens", `{"name":"created-by-api-admin","scope":"read"}`, adminOut.Secret, "")
	if byAdminToken.Code != http.StatusCreated {
		t.Fatalf("admin api token create = %d %s", byAdminToken.Code, byAdminToken.Body)
	}
	recordSecret(decodeInto[apiTokenOut](t, byAdminToken.Body.Bytes()).Secret)
	// List is newest first (created_at desc, id desc).
	all := decodeInto[apiTokenListOut](t, e.call("GET", "/api/auth/tokens", "", adminOut.Secret, "").Body.Bytes())
	if len(all.Tokens) != 3 || all.Tokens[0].Name != "created-by-api-admin" || all.Tokens[1].Name != "ops-admin" || all.Tokens[2].Name != "reporting" {
		t.Fatalf("token order = %+v", all.Tokens)
	}

	// Rotate replaces the secret, preserves metadata and clears last_used_at.
	rotated := e.admin("POST", "/api/auth/tokens/"+readOut.Token.ID+"/rotate", "")
	if rotated.Code != http.StatusOK {
		t.Fatalf("rotate = %d %s", rotated.Code, rotated.Body)
	}
	rotOut := decodeInto[apiTokenOut](t, rotated.Body.Bytes())
	recordSecret(rotOut.Secret)
	if rotOut.Secret == readOut.Secret || rotOut.Token.ID != readOut.Token.ID || rotOut.Token.Name != "reporting" ||
		rotOut.Token.Scope != "read" || rotOut.Token.CreatedAt != readOut.Token.CreatedAt ||
		rotOut.Token.ExpiresAt != nil || rotOut.Token.RevokedAt != nil || rotOut.Token.LastUsedAt != nil {
		t.Fatalf("rotated token = %+v secret changed=%v", rotOut.Token, rotOut.Secret != readOut.Secret)
	}
	if w := e.call("GET", "/api/events", "", readOut.Secret, ""); w.Code != http.StatusUnauthorized {
		t.Fatalf("old secret after rotate = %d, want 401", w.Code)
	}
	if w := e.call("GET", "/api/events", "", rotOut.Secret, ""); w.Code != http.StatusOK {
		t.Fatalf("new secret after rotate = %d %s", w.Code, w.Body)
	}
	if w := e.admin("POST", "/api/auth/tokens/0000000000000000/rotate", ""); w.Code != http.StatusNotFound || strings.TrimSpace(w.Body.String()) != `{"error":"token not found"}` {
		t.Fatalf("rotate unknown = %d %s", w.Code, w.Body)
	}

	// Revoke is idempotent, keeps the original revoked_at and blocks use/rotate.
	revoked := e.admin("DELETE", "/api/auth/tokens/"+readOut.Token.ID, "")
	if revoked.Code != http.StatusOK {
		t.Fatalf("revoke = %d %s", revoked.Code, revoked.Body)
	}
	revOut := decodeInto[apiTokenOut](t, revoked.Body.Bytes())
	if revOut.Token.RevokedAt == nil || *revOut.Token.RevokedAt != "2026-05-01T09:01:01Z" {
		t.Fatalf("revoked token = %+v", revOut.Token)
	}
	e.advance(60 * time.Second)
	again := e.admin("DELETE", "/api/auth/tokens/"+readOut.Token.ID, "")
	if again.Code != http.StatusOK {
		t.Fatalf("second revoke = %d %s", again.Code, again.Body)
	}
	if got := decodeInto[apiTokenOut](t, again.Body.Bytes()).Token.RevokedAt; got == nil || *got != "2026-05-01T09:01:01Z" {
		t.Fatalf("second revoke revoked_at = %v, want original", got)
	}
	w := e.call("GET", "/api/events", "", rotOut.Secret, "")
	if w.Code != http.StatusUnauthorized || w.Header().Get("WWW-Authenticate") != "Bearer" || strings.TrimSpace(w.Body.String()) != `{"error":"unauthorized"}` {
		t.Fatalf("revoked token use = %d %s", w.Code, w.Body)
	}
	if w := e.admin("POST", "/api/auth/tokens/"+readOut.Token.ID+"/rotate", ""); w.Code != http.StatusConflict || strings.TrimSpace(w.Body.String()) != `{"error":"token is revoked"}` {
		t.Fatalf("rotate revoked = %d %s", w.Code, w.Body)
	}
	if w := e.admin("DELETE", "/api/auth/tokens/0000000000000000", ""); w.Code != http.StatusNotFound || strings.TrimSpace(w.Body.String()) != `{"error":"token not found"}` {
		t.Fatalf("revoke unknown = %d %s", w.Code, w.Body)
	}

	// Expired tokens are rejected.
	e.advance(60 * time.Second) // now 09:03:01
	expCreate := e.admin("POST", "/api/auth/tokens", `{"name":"short","scope":"read","expires_at":"2026-05-01T09:05:00Z"}`)
	if expCreate.Code != http.StatusCreated {
		t.Fatalf("create expiring token = %d %s", expCreate.Code, expCreate.Body)
	}
	expOut := decodeInto[apiTokenOut](t, expCreate.Body.Bytes())
	recordSecret(expOut.Secret)
	if w := e.call("GET", "/api/events", "", expOut.Secret, ""); w.Code != http.StatusOK {
		t.Fatalf("expiring token before expiry = %d %s", w.Code, w.Body)
	}
	e.advance(3 * time.Minute) // now 09:06:01
	if w := e.call("GET", "/api/events", "", expOut.Secret, ""); w.Code != http.StatusUnauthorized {
		t.Fatalf("expired token = %d %s, want 401", w.Code, w.Body)
	}
	if w := e.call("GET", "/api/auth/me", "", expOut.Secret, ""); w.Code != http.StatusUnauthorized {
		t.Fatalf("expired token me = %d %s, want 401", w.Code, w.Body)
	}

	for _, secret := range secrets {
		if strings.Contains(e.logs.String(), secret) {
			t.Fatalf("secret leaked into logs: %s", e.logs.String())
		}
	}
}

func TestSessionsEndpointListRevokeAndPolicy(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t)
	aliceTok := e.login(t, "alice", "pw-alice").Token
	e.advance(30 * time.Second)
	bobTok := e.login(t, "bob", "pw-bob").Token

	// viewer cannot list or revoke sessions.
	for _, tc := range []struct{ method, path string }{
		{"GET", "/api/auth/sessions"},
		{"DELETE", "/api/auth/sessions/" + sessionIDForTest(auth.HashToken(aliceTok))},
	} {
		if w := e.call(tc.method, tc.path, "", bobTok, ""); w.Code != http.StatusForbidden || strings.TrimSpace(w.Body.String()) != `{"error":"forbidden"}` {
			t.Fatalf("viewer %s %s = %d %s, want 403", tc.method, tc.path, w.Code, w.Body)
		}
	}

	w := e.call("GET", "/api/auth/sessions", "", aliceTok, "")
	if w.Code != http.StatusOK {
		t.Fatalf("list sessions = %d %s", w.Code, w.Body)
	}
	aliceID := sessionIDForTest(auth.HashToken(aliceTok))
	bobID := sessionIDForTest(auth.HashToken(bobTok))
	for _, leaked := range []string{aliceTok, bobTok, auth.HashToken(aliceTok), auth.HashToken(bobTok)} {
		if strings.Contains(w.Body.String(), leaked) {
			t.Fatalf("sessions list leaked %q: %s", leaked, w.Body)
		}
	}
	list := decodeInto[sessionsOut](t, w.Body.Bytes())
	if len(list.Sessions) != 2 {
		t.Fatalf("sessions = %+v, want 2", list.Sessions)
	}
	want := []sessionOut{
		{ID: bobID, Username: "bob", DisplayName: "Bob Viewer", Role: "viewer",
			CreatedAt: "2026-05-01T09:00:30Z", ExpiresAt: "2026-05-01T11:00:30Z", LastSeenAt: "2026-05-01T09:00:30Z", Current: false},
		{ID: aliceID, Username: "alice", DisplayName: "Alice Admin", Role: "admin",
			CreatedAt: "2026-05-01T09:00:00Z", ExpiresAt: "2026-05-01T11:00:00Z", LastSeenAt: "2026-05-01T09:00:00Z", Current: true},
	}
	for i := range want {
		if list.Sessions[i] != want[i] {
			t.Fatalf("session %d = %+v, want %+v", i, list.Sessions[i], want[i])
		}
	}

	// Admin token sees all sessions with current=false.
	adminList := decodeInto[sessionsOut](t, e.admin("GET", "/api/auth/sessions", "").Body.Bytes())
	if len(adminList.Sessions) != 2 || adminList.Sessions[0].Current || adminList.Sessions[1].Current {
		t.Fatalf("admin token sessions current flags = %+v", adminList.Sessions)
	}

	// Invalid and unknown ids are 404 without changing sessions.
	for _, id := range []string{"", "abc", "GGGGGGGGGGGGGGGG", "0000000000000000", strings.Repeat("a", 17)} {
		w := e.admin("DELETE", "/api/auth/sessions/"+id, "")
		if w.Code != http.StatusNotFound || strings.TrimSpace(w.Body.String()) != `{"error":"session not found"}` {
			t.Fatalf("delete session id %q = %d %s, want 404", id, w.Code, w.Body)
		}
	}
	if w := e.admin("GET", "/api/auth/sessions/"+bobID, ""); w.Code != http.StatusMethodNotAllowed || w.Header().Get("Allow") != http.MethodDelete {
		t.Fatalf("GET session id = %d Allow %q, want 405 DELETE", w.Code, w.Header().Get("Allow"))
	}
	if got := decodeInto[sessionsOut](t, e.admin("GET", "/api/auth/sessions", "").Body.Bytes()); len(got.Sessions) != 2 {
		t.Fatalf("sessions changed after rejected deletes: %+v", got.Sessions)
	}

	// Revoke bob's session.
	if w := e.admin("DELETE", "/api/auth/sessions/"+bobID, ""); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"revoked":true}` {
		t.Fatalf("revoke session = %d %s", w.Code, w.Body)
	}
	if w := e.call("GET", "/api/events", "", bobTok, ""); w.Code != http.StatusUnauthorized || strings.TrimSpace(w.Body.String()) != `{"error":"unauthorized"}` {
		t.Fatalf("revoked session use = %d %s", w.Code, w.Body)
	}
	if got := decodeInto[sessionsOut](t, e.admin("GET", "/api/auth/sessions", "").Body.Bytes()); len(got.Sessions) != 1 || got.Sessions[0].ID != aliceID {
		t.Fatalf("sessions after revoke = %+v", got.Sessions)
	}
	if w := e.admin("DELETE", "/api/auth/sessions/"+bobID, ""); w.Code != http.StatusNotFound || strings.TrimSpace(w.Body.String()) != `{"error":"session not found"}` {
		t.Fatalf("revoke revoked session = %d %s, want 404", w.Code, w.Body)
	}

	// The admin session revocation is recorded in the audit trail.
	audit := decodeInto[auditListOut](t, e.admin("GET", "/api/auth/audit", "").Body.Bytes())
	found := false
	for _, entry := range audit.Entries {
		if entry.Method == http.MethodDelete && entry.Path == "/api/auth/sessions/"+bobID && entry.Status == http.StatusOK && entry.Actor == "token de administrador" {
			found = true
		}
	}
	if !found {
		t.Fatalf("audit missing session revoke entry: %+v", audit.Entries)
	}
}

func TestAdminAuditTrailAndPagination(t *testing.T) {
	e := newLoginEnv(t)
	e.enable(t) // audited: PUT /api/settings/ldap
	var secrets []string
	record := func(w *httptest.ResponseRecorder) apiTokenOut {
		out := decodeInto[apiTokenOut](t, w.Body.Bytes())
		secrets = append(secrets, out.Secret)
		return out
	}
	ops := record(e.admin("POST", "/api/auth/tokens", `{"name":"ops-admin","scope":"admin"}`))
	aliceTok := e.login(t, "alice", "pw-alice").Token
	record(e.call("POST", "/api/auth/tokens", `{"name":"reporting","scope":"read"}`, aliceTok, ""))
	record(e.call("POST", "/api/auth/tokens?foo=secretquery", `{"name":"from-api-token","scope":"read"}`, ops.Secret, ""))
	bobTok := e.login(t, "bob", "pw-bob").Token
	if w := e.call("POST", "/api/instances", `{}`, bobTok, ""); w.Code != http.StatusForbidden {
		t.Fatalf("viewer mutation = %d %s, want 403", w.Code, w.Body)
	}
	if w := e.call("GET", "/api/auth/audit", "", bobTok, ""); w.Code != http.StatusForbidden {
		t.Fatalf("viewer audit read = %d %s, want 403", w.Code, w.Body)
	}
	if w := e.call("GET", "/api/auth/audit", "", aliceTok, ""); w.Code != http.StatusOK {
		t.Fatalf("admin session audit read = %d %s", w.Code, w.Body)
	}
	if w := e.call("GET", "/api/auth/audit", "", ops.Secret, ""); w.Code != http.StatusOK {
		t.Fatalf("admin api token audit read = %d %s", w.Code, w.Body)
	}
	if w := e.admin("DELETE", "/api/auth/tokens/nope", ""); w.Code != http.StatusNotFound {
		t.Fatalf("delete unknown token = %d %s, want 404", w.Code, w.Body)
	}

	all := e.admin("GET", "/api/auth/audit", "")
	if all.Code != http.StatusOK {
		t.Fatalf("audit list = %d %s", all.Code, all.Body)
	}
	full := decodeInto[auditListOut](t, all.Body.Bytes())
	wantEntries := []auditEntryOut{
		{ID: 5, At: "2026-05-01T09:00:00Z", Actor: "token de administrador", Method: "DELETE", Path: "/api/auth/tokens/nope", Status: 404},
		{ID: 4, At: "2026-05-01T09:00:00Z", Actor: "ops-admin", Method: "POST", Path: "/api/auth/tokens", Status: 201},
		{ID: 3, At: "2026-05-01T09:00:00Z", Actor: "Alice Admin", Method: "POST", Path: "/api/auth/tokens", Status: 201},
		{ID: 2, At: "2026-05-01T09:00:00Z", Actor: "token de administrador", Method: "POST", Path: "/api/auth/tokens", Status: 201},
		{ID: 1, At: "2026-05-01T09:00:00Z", Actor: "token de administrador", Method: "PUT", Path: "/api/settings/ldap", Status: 200},
	}
	if full.HasMore || len(full.Entries) != len(wantEntries) {
		t.Fatalf("full audit = %+v, want %d entries has_more false", full, len(wantEntries))
	}
	for i := range wantEntries {
		if full.Entries[i] != wantEntries[i] {
			t.Fatalf("entry %d = %+v, want %+v", i, full.Entries[i], wantEntries[i])
		}
	}
	for _, forbidden := range append(secrets, "secretquery") {
		if strings.Contains(all.Body.String(), forbidden) {
			t.Fatalf("audit list leaked %q: %s", forbidden, all.Body)
		}
	}

	page1 := decodeInto[auditListOut](t, e.admin("GET", "/api/auth/audit?limit=2", "").Body.Bytes())
	if !page1.HasMore || len(page1.Entries) != 2 || page1.Entries[0].ID != 5 || page1.Entries[1].ID != 4 {
		t.Fatalf("page1 = %+v", page1)
	}
	page2 := decodeInto[auditListOut](t, e.admin("GET", "/api/auth/audit?limit=2&before_id=4", "").Body.Bytes())
	if !page2.HasMore || len(page2.Entries) != 2 || page2.Entries[0].ID != 3 || page2.Entries[1].ID != 2 {
		t.Fatalf("page2 = %+v", page2)
	}
	page3 := decodeInto[auditListOut](t, e.admin("GET", "/api/auth/audit?limit=2&before_id=2", "").Body.Bytes())
	if page3.HasMore || len(page3.Entries) != 1 || page3.Entries[0].ID != 1 {
		t.Fatalf("page3 = %+v", page3)
	}
	empty := decodeInto[auditListOut](t, e.admin("GET", "/api/auth/audit?before_id=1", "").Body.Bytes())
	if empty.HasMore || len(empty.Entries) != 0 || !strings.Contains(e.admin("GET", "/api/auth/audit?before_id=1", "").Body.String(), `"entries":[]`) {
		t.Fatalf("empty audit page = %+v", empty)
	}

	for _, target := range []string{
		"/api/auth/audit?limit=0",
		"/api/auth/audit?limit=501",
		"/api/auth/audit?limit=abc",
		"/api/auth/audit?before_id=0",
		"/api/auth/audit?before_id=-1",
		"/api/auth/audit?before_id=abc",
	} {
		w := e.admin("GET", target, "")
		if w.Code != http.StatusBadRequest {
			t.Fatalf("GET %s = %d %s, want 400", target, w.Code, w.Body)
		}
		body := decodeInto[map[string]any](t, w.Body.Bytes())
		if msg, ok := body["error"].(string); !ok || msg == "" {
			t.Fatalf("GET %s error body = %s", target, w.Body)
		}
	}
}

func TestAdminAuditFailureIsFailOpen(t *testing.T) {
	e := newLoginEnv(t)
	if err := e.st.Close(); err != nil {
		t.Fatal(err)
	}
	w := e.admin("POST", "/api/auth/logout", "")
	if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"ok":true}` {
		t.Fatalf("mutation with failing audit store = %d %s, want 200", w.Code, w.Body)
	}
	if !strings.Contains(e.logs.String(), "record admin audit failed") {
		t.Fatalf("audit insert failure was not logged: %s", e.logs.String())
	}
	if strings.Contains(e.logs.String(), testAdminToken) {
		t.Fatal("admin token leaked into logs")
	}
}
