package api_test

import (
	"archive/zip"
	"bytes"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	apiPassword = "Sup3r-Secret!"
	fakeBinary  = "fake-agent-binary"
)

type factoryEnv struct {
	h      http.Handler
	st     *store.Store
	binDir string
}

func newFactoryEnv(t *testing.T) factoryEnv {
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
	binDir := t.TempDir()
	h := api.NewHandlerWithFactory(st, slog.New(slog.NewTextHandler(io.Discard, nil)), api.FactoryDeps{
		Store:          st,
		MasterKey:      key,
		CA:             authority,
		AgentBinaryDir: binDir,
		AdvertiseAddr:  "https://controld.example:9443",
	}, testAdminToken)
	return factoryEnv{h: withToken(h), st: st, binDir: binDir}
}

func (e factoryEnv) do(method, target, contentType, body string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "localhost:8080"
	if contentType != "" {
		r.Header.Set("Content-Type", contentType)
	}
	w := httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	return w
}

const validBody = `{"name":"SQL 01","host":"db01.example","sql_username":"sa","sql_password":"` + apiPassword + `","categories":["login","ddl"]}`

func TestPostInstanceCreates(t *testing.T) {
	e := newFactoryEnv(t)
	w := e.do("POST", "/api/instances", "application/json; charset=utf-8", validBody)
	if w.Code != http.StatusCreated {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := w.Body.String()
	if strings.Contains(body, apiPassword) || strings.Contains(strings.ToLower(body), "password") || strings.Contains(strings.ToLower(body), "enc") {
		t.Fatalf("response leaks secret material: %s", body)
	}
	for _, want := range []string{`"id":"sql-01"`, `"name":"SQL 01"`, `"host":"db01.example"`, `"port":1433`, `"engine":"sqlserver"`, `"categories":["login","ddl"]`, `"sql_username":"sa"`} {
		if !strings.Contains(body, want) {
			t.Errorf("response missing %s: %s", want, body)
		}
	}
	got, err := e.st.GetInstance(t.Context(), "sql-01")
	if err != nil || len(got.SQLPasswordEnc) == 0 || bytes.Contains(got.SQLPasswordEnc, []byte(apiPassword)) {
		t.Fatalf("stored instance wrong: %+v err=%v", got, err)
	}
}

func TestPostInstanceRejections(t *testing.T) {
	e := newFactoryEnv(t)
	tests := []struct {
		name, ctype, body string
		want              int
	}{
		{"missing content type", "", validBody, http.StatusUnsupportedMediaType},
		{"form content type", "application/x-www-form-urlencoded", validBody, http.StatusUnsupportedMediaType},
		{"text/plain (CSRF simple request)", "text/plain", validBody, http.StatusUnsupportedMediaType},
		{"malformed json", "application/json", `{`, http.StatusBadRequest},
		{"unknown field", "application/json", `{"name":"a","host":"h","bogus":1}`, http.StatusBadRequest},
		{"empty host", "application/json", `{"name":"a","host":""}`, http.StatusBadRequest},
		{"bad category", "application/json", `{"name":"a","host":"h","categories":["nope"]}`, http.StatusBadRequest},
		{"bad port", "application/json", `{"name":"a","host":"h","port":70000}`, http.StatusBadRequest},
		{"too large", "application/json", `{"name":"` + strings.Repeat("a", 200<<10) + `","host":"h"}`, http.StatusRequestEntityTooLarge},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			w := e.do("POST", "/api/instances", tc.ctype, tc.body)
			if w.Code != tc.want {
				t.Fatalf("status = %d, want %d body=%s", w.Code, tc.want, w.Body)
			}
			if !strings.Contains(w.Body.String(), `"error"`) {
				t.Fatalf("not a JSON error: %s", w.Body)
			}
			if strings.Contains(w.Body.String(), apiPassword) {
				t.Fatal("error leaks password")
			}
		})
	}
	list, err := e.st.ListInstances(t.Context())
	if err != nil || len(list) != 0 {
		t.Fatalf("rejected requests stored instances: %v err=%v", list, err)
	}
}

func TestPostInstanceDuplicateIs409(t *testing.T) {
	e := newFactoryEnv(t)
	if w := e.do("POST", "/api/instances", "application/json", validBody); w.Code != http.StatusCreated {
		t.Fatalf("first status = %d", w.Code)
	}
	w := e.do("POST", "/api/instances", "application/json", strings.Replace(validBody, "db01.example", "other.example", 1))
	if w.Code != http.StatusConflict {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	got, _ := e.st.GetInstance(t.Context(), "sql-01")
	if got.Host != "db01.example" {
		t.Fatalf("duplicate changed stored row: %+v", got)
	}
}

func TestPostInstanceKeepsHostMiddlewareAndListStillGET(t *testing.T) {
	e := newFactoryEnv(t)
	r := httptest.NewRequest("POST", "/api/instances", strings.NewReader(validBody))
	r.Host = "evil.example"
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	if w.Code != http.StatusForbidden {
		t.Fatalf("non-loopback host status = %d", w.Code)
	}
	if w := e.do("PUT", "/api/instances", "application/json", validBody); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("PUT status = %d", w.Code)
	}
	if w := e.do("GET", "/api/instances", "", ""); w.Code != http.StatusOK {
		t.Fatalf("GET list status = %d", w.Code)
	}
}

func TestAgentBundleStreamsZip(t *testing.T) {
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	for osName, bin := range map[string]string{"windows": "agent-bin.exe", "linux": "agent-bin"} {
		t.Run(osName, func(t *testing.T) {
			if err := os.WriteFile(filepath.Join(e.binDir, bin), []byte(fakeBinary), 0o600); err != nil {
				t.Fatal(err)
			}
			w := e.do("GET", "/api/instances/sql-01/agent-bundle?os="+osName, "", "")
			if w.Code != http.StatusOK {
				t.Fatalf("status = %d body=%s", w.Code, w.Body)
			}
			if ct := w.Header().Get("Content-Type"); ct != "application/zip" {
				t.Fatalf("content type = %q", ct)
			}
			wantCD := `attachment; filename="sqlaudit-agent-sql-01-` + osName + `.zip"`
			if cd := w.Header().Get("Content-Disposition"); cd != wantCD {
				t.Fatalf("content disposition = %q, want %q", cd, wantCD)
			}
			zr, err := zip.NewReader(bytes.NewReader(w.Body.Bytes()), int64(w.Body.Len()))
			if err != nil {
				t.Fatalf("response is not a zip: %v", err)
			}
			names := map[string]bool{}
			for _, f := range zr.File {
				names[f.Name] = true
			}
			for _, n := range []string{bin, "client.crt", "client.key", "ca.crt", "install-windows.ps1"} {
				if !names[n] {
					t.Errorf("bundle missing %s: %v", n, names)
				}
			}
		})
	}
}

func TestAgentBundleErrors(t *testing.T) {
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	tests := []struct {
		name, target string
		want         int
		contains     string
	}{
		{"unknown instance", "/api/instances/nope/agent-bundle?os=linux", http.StatusNotFound, ""},
		{"missing os", "/api/instances/sql-01/agent-bundle", http.StatusBadRequest, "os"},
		{"bad os", "/api/instances/sql-01/agent-bundle?os=darwin", http.StatusBadRequest, "os"},
		{"binary missing", "/api/instances/sql-01/agent-bundle?os=windows", http.StatusServiceUnavailable, filepath.Join(e.binDir, "agent-bin.exe")},
		{"unknown subpath", "/api/instances/sql-01/other", http.StatusNotFound, ""},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			w := e.do("GET", tc.target, "", "")
			if w.Code != tc.want {
				t.Fatalf("status = %d, want %d body=%s", w.Code, tc.want, w.Body)
			}
			if ct := w.Header().Get("Content-Type"); ct != "application/json" {
				t.Fatalf("content type = %q", ct)
			}
			if tc.contains != "" && !strings.Contains(strings.ReplaceAll(w.Body.String(), `\\`, `\`), tc.contains) {
				t.Fatalf("body %s does not contain %q", w.Body, tc.contains)
			}
		})
	}
	if w := e.do("POST", "/api/instances/sql-01/agent-bundle?os=linux", "application/json", "{}"); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("POST bundle status = %d", w.Code)
	}
}

func TestFactoryRoutesUnavailableWithoutFactory(t *testing.T) {
	h, _ := newTestHandler(t)
	r := httptest.NewRequest("POST", "/api/instances", strings.NewReader(validBody))
	r.Host = "localhost"
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusServiceUnavailable {
		t.Fatalf("status = %d", w.Code)
	}
}

func TestPostInstanceAuditPathSQLAuthAndBundleConf(t *testing.T) {
	e := newFactoryEnv(t)
	body := `{"name":"Win 01","host":"win01.example","audit_path":"D:\\SqlAudit","categories":["dml"]}`
	w := e.do("POST", "/api/instances", "application/json", body)
	if w.Code != http.StatusCreated {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	var got map[string]any
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	if got["audit_path"] != "D:\\SqlAudit" || got["sql_auth"] != "windows" {
		t.Fatalf("response = %v", got)
	}
	// SQL user given: default auth is sql; password never echoed.
	w = e.do("POST", "/api/instances", "application/json", validBody)
	if w.Code != http.StatusCreated || strings.Contains(w.Body.String(), apiPassword) ||
		!strings.Contains(w.Body.String(), `"sql_auth":"sql"`) {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	if w = e.do("POST", "/api/instances", "application/json", `{"name":"Bad","host":"h","sql_auth":"kerberos"}`); w.Code != http.StatusBadRequest {
		t.Fatalf("bad sql_auth status = %d body=%s", w.Code, w.Body)
	}

	if err := os.WriteFile(filepath.Join(e.binDir, "agent-bin"), []byte(fakeBinary), 0o600); err != nil {
		t.Fatal(err)
	}
	w = e.do("GET", "/api/instances/sql-01/agent-bundle?os=linux", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("bundle status = %d body=%s", w.Code, w.Body)
	}
	zr, err := zip.NewReader(bytes.NewReader(w.Body.Bytes()), int64(w.Body.Len()))
	if err != nil {
		t.Fatal(err)
	}
	for _, f := range zr.File {
		if f.Name == "agent-flags.txt" {
			t.Fatal("agent-flags.txt still bundled")
		}
		rc, err := f.Open()
		if err != nil {
			t.Fatal(err)
		}
		data, _ := io.ReadAll(rc)
		_ = rc.Close()
		if f.Name == "agent.conf" {
			if !bytes.Contains(data, []byte("SQL_PASSWORD="+apiPassword)) || !bytes.Contains(data, []byte("SOURCE=sqlserver")) {
				t.Fatalf("agent.conf not prefilled:\n%s", data)
			}
		} else if bytes.Contains(data, []byte(apiPassword)) {
			t.Fatalf("%s leaks the password", f.Name)
		}
	}
}
