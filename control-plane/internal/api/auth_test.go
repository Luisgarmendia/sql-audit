package api_test

import (
	"bytes"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/store"
)

const testAdminToken = "tok-0123456789abcdefghijklmnopqrstuvwxyz-ABCDEF"

// withToken adds the admin bearer token to requests that carry no
// Authorization header, so pre-auth behavior tests can keep using plain requests.
func withToken(h http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") == "" {
			r.Header.Set("Authorization", "Bearer "+testAdminToken)
		}
		h.ServeHTTP(w, r)
	})
}

func newAuthHandler(t *testing.T, logs io.Writer) http.Handler {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	key := bytes.Repeat([]byte{7}, 32)
	authority, err := ca.LoadOrCreate(t.TempDir(), key)
	if err != nil {
		t.Fatalf("ca: %v", err)
	}
	log := slog.New(slog.NewTextHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	return api.NewHandlerWithFactory(st, log, api.FactoryDeps{
		Store: st, MasterKey: key, CA: authority,
		AgentBinaryDir: t.TempDir(), AdvertiseAddr: "https://controld.example:9443",
	}, testAdminToken)
}

func doAuth(h http.Handler, method, target, body, authz string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "127.0.0.1:8080"
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	if authz != "" {
		r.Header.Set("Authorization", authz)
	}
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func TestAPIRoutesRequireAdminToken(t *testing.T) {
	var logs bytes.Buffer
	h := newAuthHandler(t, &logs)
	if w := doAuth(h, "POST", "/api/instances", authBody, "Bearer "+testAdminToken); w.Code != http.StatusCreated {
		t.Fatalf("seed instance status = %d body=%s", w.Code, w.Body)
	}
	routes := []struct {
		method, target, body string
		want                 int
	}{
		{"GET", "/api/events", "", 200},
		{"GET", "/api/events/nope", "", 404},
		{"GET", "/api/instances", "", 200},
		{"GET", "/api/instances/sql-01/agent-bundle?os=linux", "", 503},
		{"GET", "/api/databases", "", 200},
		{"GET", "/api/agents", "", 200},
		{"GET", "/api/update", "", 200},
		{"GET", "/api/update/installer", "", 404},
		{"POST", "/api/update/apply", "", 409},
		{"GET", "/api/overview", "", 200},
		{"GET", "/api/session", "", 200},
		{"GET", "/api/unknown", "", 404},
		{"GET", "/api", "", 404},
		{"POST", "/api/instances", strings.Replace(authBody, "sql-01", "sql-02", 1), 201},
	}
	wrong := []struct{ name, header string }{
		{"missing", ""},
		{"wrong token", "Bearer " + strings.Repeat("x", len(testAdminToken))},
		{"shorter prefix", "Bearer " + testAdminToken[:10]},
		{"wrong scheme", "Basic " + testAdminToken},
		{"no scheme", testAdminToken},
		{"empty bearer", "Bearer "},
	}
	for _, rt := range routes {
		for _, bad := range wrong {
			t.Run(rt.method+" "+rt.target+" "+bad.name, func(t *testing.T) {
				before, _ := listInstanceCount(h)
				w := doAuth(h, rt.method, rt.target, rt.body, bad.header)
				if w.Code != http.StatusUnauthorized {
					t.Fatalf("status = %d, want 401; body %s", w.Code, w.Body)
				}
				if got := w.Header().Get("WWW-Authenticate"); got != "Bearer" {
					t.Fatalf("WWW-Authenticate = %q", got)
				}
				if got := strings.TrimSpace(w.Body.String()); got != `{"error":"unauthorized"}` {
					t.Fatalf("body = %s", got)
				}
				if ct := w.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
					t.Fatalf("content-type = %q", ct)
				}
				if after, _ := listInstanceCount(h); after != before {
					t.Fatalf("rejected request changed instances: %d -> %d", before, after)
				}
			})
		}
		t.Run(rt.method+" "+rt.target+" valid token", func(t *testing.T) {
			w := doAuth(h, rt.method, rt.target, rt.body, "Bearer "+testAdminToken)
			if w.Code != rt.want {
				t.Fatalf("status = %d, want %d; body %s", w.Code, rt.want, w.Body)
			}
		})
	}
	if strings.Contains(logs.String(), testAdminToken) {
		t.Fatal("admin token leaked into logs")
	}
}

const authBody = `{"name":"sql-01","host":"db01.example","sql_username":"sa","sql_password":"pw","categories":["login"]}`

func listInstanceCount(h http.Handler) (int, error) {
	w := doAuth(h, "GET", "/api/instances", "", "Bearer "+testAdminToken)
	var items []map[string]any
	err := json.Unmarshal(w.Body.Bytes(), &items)
	return len(items), err
}

func TestSessionValidToken(t *testing.T) {
	h := newAuthHandler(t, io.Discard)
	w := doAuth(h, "GET", "/api/session", "", "Bearer "+testAdminToken)
	if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"ok":true}` {
		t.Fatalf("status = %d body = %s", w.Code, w.Body)
	}
}

func TestStaticStaysPublic(t *testing.T) {
	h := newAuthHandler(t, io.Discard)
	if w := doAuth(h, "GET", "/", "", ""); w.Code != http.StatusOK {
		t.Fatalf("/ status = %d", w.Code)
	}
}

func TestHostCheckRunsBeforeAuth(t *testing.T) {
	h := newAuthHandler(t, io.Discard)
	r := httptest.NewRequest("GET", "/api/events", nil)
	r.Host = "evil.example.com"
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusForbidden {
		t.Fatalf("status = %d, want 403", w.Code)
	}
}

func TestHandlerWithoutTokenRejectsEverything(t *testing.T) {
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), "")
	for _, authz := range []string{"", "Bearer ", "Bearer x"} {
		if w := doAuth(h, "GET", "/api/events", "", authz); w.Code != http.StatusUnauthorized {
			t.Fatalf("authz %q: status = %d, want 401", authz, w.Code)
		}
	}
}
