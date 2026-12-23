package api_test

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"compress/gzip"
	"encoding/binary"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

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

func TestScriptsListEmptyOptionsAreArrays(t *testing.T) {
	e := newFactoryEnv(t)
	if w := e.do("POST", "/api/instances", "application/json", validBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
	w := e.do("GET", "/api/instances/sql-01/scripts", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), `"options":null`) {
		t.Fatalf("scripts response has null options: %s", w.Body)
	}
	var got []struct {
		Name    string          `json:"name"`
		Options json.RawMessage `json:"options"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	byName := map[string]string{}
	for _, s := range got {
		byName[s.Name] = string(s.Options)
	}
	for _, name := range []string{"verify", "rollback"} {
		if byName[name] != "[]" {
			t.Errorf("%s options = %s, want []", name, byName[name])
		}
	}
}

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
		platformDir := osName + "-amd64"
		t.Run(osName, func(t *testing.T) {
			if err := writeAgentBinary(e.binDir, platformDir, bin); err != nil {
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
		{"binary missing", "/api/instances/sql-01/agent-bundle?os=windows", http.StatusServiceUnavailable, filepath.Join(e.binDir, "windows-amd64", "agent-bin.exe")},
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
	body := `{"name":"Win 01","host":"win01.example","audit_path":"F:\\SQLAudit\\*.sqlaudit","categories":["dml"]}`
	w := e.do("POST", "/api/instances", "application/json", body)
	if w.Code != http.StatusCreated {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	var got map[string]any
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	if got["audit_path"] != "F:\\SQLAudit\\*.sqlaudit" || got["sql_auth"] != "windows" {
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

	if err := writeAgentBinary(e.binDir, "linux-amd64", "agent-bin"); err != nil {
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

const fakeStub = "MZ-fake-setup-stub"

func zipEntries(t *testing.T, data []byte) map[string][]byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		t.Fatalf("payload is not a zip: %v", err)
	}
	out := map[string][]byte{}
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatal(err)
		}
		b, _ := io.ReadAll(rc)
		_ = rc.Close()
		out[f.Name] = b
	}
	return out
}

func assertPayload(t *testing.T, entries map[string][]byte, bin string) {
	t.Helper()
	want := []string{bin, "agent.conf", "client.crt", "client.key", "ca.crt", "setup-sql-audit.sql", "README.txt"}
	if len(entries) != len(want) {
		t.Fatalf("entries = %d, want exactly %v", len(entries), want)
	}
	for _, n := range want {
		data, ok := entries[n]
		if !ok {
			t.Fatalf("payload missing %s", n)
		}
		leaks := bytes.Contains(data, []byte(apiPassword))
		if n == "agent.conf" && !leaks {
			t.Fatal("agent.conf lacks the password")
		}
		if n != "agent.conf" && leaks {
			t.Fatalf("%s leaks the password", n)
		}
	}
}

func TestAgentInstallerWindows(t *testing.T) {
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	if err := writeAgentBinary(e.binDir, "windows-amd64", "agent-bin.exe"); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(e.binDir, "sqlaudit-agent-setup.exe"), []byte(fakeStub), 0o600); err != nil {
		t.Fatal(err)
	}
	w := e.do("GET", "/api/instances/sql-01/agent-installer?os=windows", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	h := w.Header()
	if h.Get("Content-Type") != "application/vnd.microsoft.portable-executable" ||
		h.Get("Content-Disposition") != `attachment; filename="sqlaudit-agent-setup-sql-01.exe"` ||
		h.Get("Cache-Control") != "no-store" {
		t.Fatalf("headers = %v", h)
	}
	body := w.Body.Bytes()
	if !bytes.HasPrefix(body, []byte(fakeStub)) {
		t.Fatal("installer does not start with the stub")
	}
	trailer := body[len(body)-16:]
	if string(trailer[8:]) != "SQLAUDT1" {
		t.Fatalf("trailer magic = %q", trailer[8:])
	}
	n := binary.LittleEndian.Uint64(trailer[:8])
	if int(n) != len(body)-len(fakeStub)-16 {
		t.Fatalf("payload length = %d, body %d", n, len(body))
	}
	payload := body[len(fakeStub) : len(body)-16]
	assertPayload(t, zipEntries(t, payload), "agent-bin.exe")
}

func TestAgentInstallerLinux(t *testing.T) {
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	if err := writeAgentBinary(e.binDir, "linux-amd64", "agent-bin"); err != nil {
		t.Fatal(err)
	}
	w := e.do("GET", "/api/instances/sql-01/agent-installer?os=linux", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	h := w.Header()
	if h.Get("Content-Type") != "application/x-sh" ||
		h.Get("Content-Disposition") != `attachment; filename="sqlaudit-agent-sql-01.run"` ||
		h.Get("Cache-Control") != "no-store" {
		t.Fatalf("headers = %v", h)
	}
	body := w.Body.Bytes()
	if !bytes.HasPrefix(body, []byte("#!/bin/sh\n")) {
		t.Fatal("missing shebang")
	}
	marker := []byte("\n__SQLAUDIT_PAYLOAD__\n")
	i := bytes.Index(body, marker)
	if i < 0 {
		t.Fatal("payload marker not found")
	}
	header := body[:i]
	for _, want := range []string{"--check", "install --config agent.conf", "--quiet", "--extract", "id -u"} {
		if !bytes.Contains(header, []byte(want)) {
			t.Errorf("header lacks %q", want)
		}
	}
	gz, err := gzip.NewReader(bytes.NewReader(body[i+len(marker):]))
	if err != nil {
		t.Fatalf("payload is not gzip: %v", err)
	}
	tr := tar.NewReader(gz)
	entries := map[string][]byte{}
	for {
		hd, err := tr.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		entries[hd.Name], _ = io.ReadAll(tr)
	}
	assertPayload(t, entries, "agent-bin")
}

func TestAgentInstallerErrors(t *testing.T) {
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	if err := writeAgentBinary(e.binDir, "windows-amd64", "agent-bin.exe"); err != nil {
		t.Fatal(err)
	}
	tests := []struct {
		name, target string
		want         int
		contains     string
	}{
		{"stub missing", "/api/instances/sql-01/agent-installer?os=windows", http.StatusServiceUnavailable, filepath.Join(e.binDir, "sqlaudit-agent-setup.exe")},
		{"linux binary missing", "/api/instances/sql-01/agent-installer?os=linux", http.StatusServiceUnavailable, filepath.Join(e.binDir, "linux-amd64", "agent-bin")},
		{"unknown instance", "/api/instances/nope/agent-installer?os=linux", http.StatusNotFound, ""},
		{"bad os", "/api/instances/sql-01/agent-installer?os=darwin", http.StatusBadRequest, "os"},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			w := e.do("GET", tc.target, "", "")
			if w.Code != tc.want || w.Header().Get("Content-Type") != "application/json" {
				t.Fatalf("status = %d ct=%q body=%s", w.Code, w.Header().Get("Content-Type"), w.Body)
			}
			if !strings.Contains(strings.ReplaceAll(w.Body.String(), `\\`, `\`), tc.contains) {
				t.Fatalf("body %s does not contain %q", w.Body, tc.contains)
			}
		})
	}
}

func TestAgentInstallerRequiresToken(t *testing.T) {
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	h := api.NewHandlerWithFactory(st, slog.New(slog.NewTextHandler(io.Discard, nil)), api.FactoryDeps{Store: st}, testAdminToken)
	r := httptest.NewRequest("GET", "/api/instances/sql-01/agent-installer?os=linux", nil)
	r.Host = "localhost:8080"
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusUnauthorized {
		t.Fatalf("status = %d", w.Code)
	}
}

func TestAgentInstallerLinuxExtractAppliesOverrides(t *testing.T) {
	sh, err := exec.LookPath("sh")
	if err != nil {
		t.Skip("sh not available")
	}
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	if err := writeAgentBinary(e.binDir, "linux-amd64", "agent-bin"); err != nil {
		t.Fatal(err)
	}
	w := e.do("GET", "/api/instances/sql-01/agent-installer?os=linux", "", "")
	run := filepath.Join(t.TempDir(), "x.run")
	if err := os.WriteFile(run, w.Body.Bytes(), 0o700); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(t.TempDir(), "out")
	cmd := exec.Command(sh, run, "--extract", dir, "SQL_HOST=a|b&c\\d", "SQL_PASSWORD=p #x")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("run failed: %v\n%s", err, out)
	}
	conf, err := os.ReadFile(filepath.Join(dir, "agent.conf"))
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"\nSQL_HOST=a|b&c\\d\n", "\nSQL_PASSWORD=\"p #x\"\n", "\nSQL_USER=sa\n"} {
		if !bytes.Contains(conf, []byte(want)) {
			t.Errorf("agent.conf lacks %q:\n%s", want, conf)
		}
	}
	if out, err := exec.Command(sh, run, "--extract", dir, "NOPE=1").CombinedOutput(); err == nil || !bytes.Contains(out, []byte("unknown variable")) {
		t.Fatalf("unknown variable accepted: %v %s", err, out)
	}
}

func TestPatchInstanceUpdatesOnlyProvidedFields(t *testing.T) {
	e := newFactoryEnv(t)
	if w := e.do("POST", "/api/instances", "application/json", validBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
	before, err := e.st.GetInstance(t.Context(), "sql-01")
	if err != nil {
		t.Fatal(err)
	}
	patch := `{"name":"Renamed","port":14330,"environment":"prod","audit_path":"F:\\SQLAudit\\*.sqlaudit","categories":["ddl","admin"]}`
	w := e.do("PATCH", "/api/instances/sql-01", "application/json", patch)
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := w.Body.String()
	for _, forbidden := range []string{apiPassword, "password", "enc"} {
		if strings.Contains(strings.ToLower(body), strings.ToLower(forbidden)) {
			t.Fatalf("response leaks secret material %q: %s", forbidden, body)
		}
	}
	var got map[string]any
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	if got["id"] != "sql-01" || got["name"] != "Renamed" || got["host"] != "db01.example" ||
		got["port"] != float64(14330) || got["environment"] != "prod" ||
		got["engine"] != "sqlserver" || got["sql_username"] != "sa" ||
		got["sql_auth"] != "sql" || got["audit_path"] != `F:\SQLAudit\*.sqlaudit` {
		t.Fatalf("unexpected response: %v", got)
	}
	cats, ok := got["categories"].([]any)
	if !ok || len(cats) != 2 || cats[0] != "ddl" || cats[1] != "admin" {
		t.Fatalf("categories = %#v", got["categories"])
	}
	if got["created_at"] != before.CreatedAt.UTC().Format(time.RFC3339Nano) {
		t.Fatalf("created_at = %v, want %v", got["created_at"], before.CreatedAt)
	}
	stored, err := e.st.GetInstance(t.Context(), "sql-01")
	if err != nil {
		t.Fatal(err)
	}
	if stored.ID != "sql-01" || stored.Name != "Renamed" || stored.Host != "db01.example" ||
		stored.Port != 14330 || stored.Environment != "prod" || stored.Engine != "sqlserver" ||
		stored.SQLUsername != "sa" || stored.SQLAuth != "sql" ||
		stored.AuditPath != `F:\SQLAudit\*.sqlaudit` || stored.Categories != "ddl,admin" {
		t.Fatalf("stored row mismatch: %+v", stored)
	}
	if !bytes.Equal(stored.SQLPasswordEnc, before.SQLPasswordEnc) {
		t.Fatal("partial update changed the stored password ciphertext")
	}
	if !stored.CreatedAt.Equal(before.CreatedAt) {
		t.Fatalf("created_at changed: %v -> %v", before.CreatedAt, stored.CreatedAt)
	}
}

func TestPatchInstancePasswordKeepReplaceClear(t *testing.T) {
	newPassword := "New-Secret!"
	t.Run("omitted keeps password", func(t *testing.T) {
		e := newFactoryEnv(t)
		e.do("POST", "/api/instances", "application/json", validBody)
		before, _ := e.st.GetInstance(t.Context(), "sql-01")
		w := e.do("PATCH", "/api/instances/sql-01", "application/json", `{"environment":"prod"}`)
		if w.Code != http.StatusOK {
			t.Fatalf("status = %d body=%s", w.Code, w.Body)
		}
		after, _ := e.st.GetInstance(t.Context(), "sql-01")
		if !bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) {
			t.Fatal("omitted password changed stored ciphertext")
		}
	})
	t.Run("empty keeps password", func(t *testing.T) {
		e := newFactoryEnv(t)
		e.do("POST", "/api/instances", "application/json", validBody)
		before, _ := e.st.GetInstance(t.Context(), "sql-01")
		w := e.do("PATCH", "/api/instances/sql-01", "application/json", `{"sql_password":""}`)
		if w.Code != http.StatusOK {
			t.Fatalf("status = %d body=%s", w.Code, w.Body)
		}
		after, _ := e.st.GetInstance(t.Context(), "sql-01")
		if !bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) {
			t.Fatal("empty password changed stored ciphertext")
		}
	})
	t.Run("non-empty replaces password", func(t *testing.T) {
		e := newFactoryEnv(t)
		e.do("POST", "/api/instances", "application/json", validBody)
		before, _ := e.st.GetInstance(t.Context(), "sql-01")
		w := e.do("PATCH", "/api/instances/sql-01", "application/json", `{"sql_password":"`+newPassword+`"}`)
		if w.Code != http.StatusOK {
			t.Fatalf("status = %d body=%s", w.Code, w.Body)
		}
		if strings.Contains(w.Body.String(), newPassword) || strings.Contains(w.Body.String(), apiPassword) {
			t.Fatalf("response leaks password: %s", w.Body)
		}
		after, _ := e.st.GetInstance(t.Context(), "sql-01")
		if bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) {
			t.Fatal("new password did not replace stored ciphertext")
		}
		if bytes.Contains(after.SQLPasswordEnc, []byte(newPassword)) || bytes.Contains(after.SQLPasswordEnc, []byte(apiPassword)) {
			t.Fatal("stored blob contains plaintext password")
		}
		if err := writeAgentBinary(e.binDir, "linux-amd64", "agent-bin"); err != nil {
			t.Fatal(err)
		}
		bw := e.do("GET", "/api/instances/sql-01/agent-bundle?os=linux", "", "")
		if bw.Code != http.StatusOK {
			t.Fatalf("bundle status = %d body=%s", bw.Code, bw.Body)
		}
		entries := zipEntries(t, bw.Body.Bytes())
		conf := entries["agent.conf"]
		if !bytes.Contains(conf, []byte("SQL_PASSWORD="+newPassword)) || bytes.Contains(conf, []byte(apiPassword)) {
			t.Fatalf("agent.conf does not use the new password:\n%s", conf)
		}
	})
	t.Run("switching to windows clears credentials", func(t *testing.T) {
		e := newFactoryEnv(t)
		e.do("POST", "/api/instances", "application/json", validBody)
		w := e.do("PATCH", "/api/instances/sql-01", "application/json", `{"sql_auth":"windows"}`)
		if w.Code != http.StatusOK {
			t.Fatalf("status = %d body=%s", w.Code, w.Body)
		}
		body := w.Body.String()
		if strings.Contains(body, apiPassword) || strings.Contains(strings.ToLower(body), "password") {
			t.Fatalf("response leaks password: %s", body)
		}
		var got map[string]any
		if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
			t.Fatal(err)
		}
		if got["sql_auth"] != "windows" || got["sql_username"] != "" {
			t.Fatalf("response = %v", got)
		}
		stored, _ := e.st.GetInstance(t.Context(), "sql-01")
		if stored.SQLAuth != "windows" || stored.SQLUsername != "" || stored.SQLPasswordEnc != nil {
			t.Fatalf("stored credentials not cleared: %+v", stored)
		}
	})
}

func TestPatchInstanceSwitchToSQLRequiresUsername(t *testing.T) {
	e := newFactoryEnv(t)
	winBody := `{"name":"Win 01","host":"win01.example","audit_path":"F:\\SQLAudit\\*.sqlaudit","categories":["login"]}`
	if w := e.do("POST", "/api/instances", "application/json", winBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
	before, err := e.st.GetInstance(t.Context(), "win-01")
	if err != nil {
		t.Fatal(err)
	}
	w := e.do("PATCH", "/api/instances/win-01", "application/json", `{"sql_auth":"sql"}`)
	if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), `"error"`) {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	after, err := e.st.GetInstance(t.Context(), "win-01")
	if err != nil {
		t.Fatal(err)
	}
	if after.SQLAuth != before.SQLAuth || after.SQLUsername != before.SQLUsername ||
		after.SQLPasswordEnc != nil || !after.UpdatedAt.Equal(before.UpdatedAt) {
		t.Fatalf("rejected update changed stored row: before %+v after %+v", before, after)
	}
	w = e.do("PATCH", "/api/instances/win-01", "application/json", `{"sql_auth":"sql","sql_username":"sa","sql_password":"Secret-Pw!"}`)
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), "Secret-Pw!") || strings.Contains(strings.ToLower(w.Body.String()), "password") {
		t.Fatalf("response leaks password: %s", w.Body)
	}
	after, err = e.st.GetInstance(t.Context(), "win-01")
	if err != nil {
		t.Fatal(err)
	}
	if after.SQLAuth != "sql" || after.SQLUsername != "sa" || len(after.SQLPasswordEnc) == 0 {
		t.Fatalf("stored credentials wrong: %+v", after)
	}
}

func TestPatchInstanceErrorsLeaveStateUnchanged(t *testing.T) {
	e := newFactoryEnv(t)
	if w := e.do("POST", "/api/instances", "application/json", validBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
	before, err := e.st.GetInstance(t.Context(), "sql-01")
	if err != nil {
		t.Fatal(err)
	}
	leakPassword := "Leaky-Secret!"
	tests := []struct {
		name, ctype, body string
		want              int
	}{
		{"missing content type", "", `{"name":"x"}`, http.StatusUnsupportedMediaType},
		{"text/plain", "text/plain", `{"name":"x"}`, http.StatusUnsupportedMediaType},
		{"malformed json", "application/json", `{`, http.StatusBadRequest},
		{"unknown field", "application/json", `{"name":"x","bogus":1}`, http.StatusBadRequest},
		{"engine field rejected", "application/json", `{"engine":"mysql"}`, http.StatusBadRequest},
		{"id field rejected", "application/json", `{"id":"other"}`, http.StatusBadRequest},
		{"empty host", "application/json", `{"host":""}`, http.StatusBadRequest},
		{"whitespace host", "application/json", `{"host":"   "}`, http.StatusBadRequest},
		{"bad port", "application/json", `{"port":70000}`, http.StatusBadRequest},
		{"bad category", "application/json", `{"categories":["nope"]}`, http.StatusBadRequest},
		{"bad sql_auth", "application/json", `{"sql_auth":"kerberos"}`, http.StatusBadRequest},
		{"bad audit path", "application/json", `{"audit_path":"D:\\a'b"}`, http.StatusBadRequest},
		{"bad host with password", "application/json", `{"host":"","sql_password":"` + leakPassword + `"}`, http.StatusBadRequest},
		{"too large", "application/json", `{"name":"` + strings.Repeat("a", 200<<10) + `"}`, http.StatusRequestEntityTooLarge},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			w := e.do("PATCH", "/api/instances/sql-01", tc.ctype, tc.body)
			if w.Code != tc.want {
				t.Fatalf("status = %d, want %d body=%s", w.Code, tc.want, w.Body)
			}
			if !strings.Contains(w.Body.String(), `"error"`) {
				t.Fatalf("not a JSON error: %s", w.Body)
			}
			if strings.Contains(w.Body.String(), apiPassword) || strings.Contains(w.Body.String(), leakPassword) {
				t.Fatal("error leaks password")
			}
		})
	}
	w := e.do("PATCH", "/api/instances/nope", "application/json", `{"name":"x"}`)
	if w.Code != http.StatusNotFound || !strings.Contains(w.Body.String(), `"error"`) {
		t.Fatalf("unknown id status = %d body=%s", w.Code, w.Body)
	}
	after, err := e.st.GetInstance(t.Context(), "sql-01")
	if err != nil {
		t.Fatal(err)
	}
	if after.Name != before.Name || after.Host != before.Host || after.Port != before.Port ||
		after.Environment != before.Environment || after.SQLUsername != before.SQLUsername ||
		after.SQLAuth != before.SQLAuth || after.AuditPath != before.AuditPath ||
		after.Categories != before.Categories || !bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) ||
		!after.UpdatedAt.Equal(before.UpdatedAt) || !after.CreatedAt.Equal(before.CreatedAt) {
		t.Fatalf("rejected requests changed stored row: before %+v after %+v", before, after)
	}
	list, err := e.st.ListInstances(t.Context())
	if err != nil || len(list) != 1 {
		t.Fatalf("instances after rejections: %v err=%v", list, err)
	}
}

func TestPatchInstanceRequiresAuthAndLoopbackHost(t *testing.T) {
	e := newFactoryEnv(t)
	if w := e.do("POST", "/api/instances", "application/json", validBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
	before, _ := e.st.GetInstance(t.Context(), "sql-01")
	raw := api.NewHandlerWithFactory(e.st, slog.New(slog.NewTextHandler(io.Discard, nil)), api.FactoryDeps{
		Store: e.st,
	}, testAdminToken)
	r := httptest.NewRequest("PATCH", "/api/instances/sql-01", strings.NewReader(`{"name":"Renamed"}`))
	r.Host = "localhost:8080"
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	raw.ServeHTTP(w, r)
	if w.Code != http.StatusUnauthorized {
		t.Fatalf("unauthenticated patch status = %d body=%s", w.Code, w.Body)
	}
	r = httptest.NewRequest("PATCH", "/api/instances/sql-01", strings.NewReader(`{"name":"Renamed"}`))
	r.Host = "evil.example"
	r.Header.Set("Content-Type", "application/json")
	w = httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	if w.Code != http.StatusForbidden {
		t.Fatalf("non-loopback host status = %d body=%s", w.Code, w.Body)
	}
	after, _ := e.st.GetInstance(t.Context(), "sql-01")
	if after.Name != before.Name || !bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) ||
		!after.UpdatedAt.Equal(before.UpdatedAt) {
		t.Fatalf("rejected request changed stored row: before %+v after %+v", before, after)
	}
}

func TestGetInstanceDetailForEdit(t *testing.T) {
	e := newFactoryEnv(t)
	if w := e.do("POST", "/api/instances", "application/json", validBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
	w := e.do("GET", "/api/instances/sql-01", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), apiPassword) || strings.Contains(strings.ToLower(w.Body.String()), "password") {
		t.Fatalf("detail response leaks password: %s", w.Body)
	}
	var got map[string]any
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	if got["id"] != "sql-01" || got["name"] != "SQL 01" || got["host"] != "db01.example" ||
		got["port"] != float64(1433) || got["sql_username"] != "sa" ||
		got["sql_auth"] != "sql" || got["audit_path"] != "" {
		t.Fatalf("unexpected detail: %v", got)
	}
	if w := e.do("GET", "/api/instances/nope", "", ""); w.Code != http.StatusNotFound {
		t.Fatalf("unknown detail status = %d body=%s", w.Code, w.Body)
	}
}

// writeAgentBinary writes the fake agent binary at <binDir>/<parts...>.
func writeAgentBinary(binDir string, parts ...string) error {
	path := filepath.Join(append([]string{binDir}, parts...)...)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	return os.WriteFile(path, []byte(fakeBinary), 0o600)
}

func bundleEntry(t *testing.T, w *httptest.ResponseRecorder, name string) []byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(w.Body.Bytes()), int64(w.Body.Len()))
	if err != nil {
		t.Fatalf("response is not a zip: %v", err)
	}
	for _, f := range zr.File {
		if f.Name == name {
			rc, err := f.Open()
			if err != nil {
				t.Fatal(err)
			}
			defer func() { _ = rc.Close() }()
			b, _ := io.ReadAll(rc)
			return b
		}
	}
	t.Fatalf("bundle has no %s", name)
	return nil
}

func TestAgentBundleFlatLayoutFallback(t *testing.T) {
	// A flat windows binary (the original layout) still serves Windows.
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	if err := writeAgentBinary(e.binDir, "agent-bin.exe"); err != nil {
		t.Fatal(err)
	}
	w := e.do("GET", "/api/instances/sql-01/agent-bundle?os=windows", "", "")
	if w.Code != http.StatusOK || string(bundleEntry(t, w, "agent-bin.exe")) != fakeBinary {
		t.Fatalf("flat windows status = %d body=%s", w.Code, w.Body)
	}

	// A flat linux binary serves Linux only when controld itself is linux/amd64.
	if err := writeAgentBinary(e.binDir, "agent-bin"); err != nil {
		t.Fatal(err)
	}
	w = e.do("GET", "/api/instances/sql-01/agent-bundle?os=linux", "", "")
	if runtime.GOOS == "linux" && runtime.GOARCH == "amd64" {
		if w.Code != http.StatusOK {
			t.Fatalf("flat linux on linux/amd64 status = %d body=%s", w.Code, w.Body)
		}
	} else if w.Code != http.StatusServiceUnavailable || !strings.Contains(w.Body.String(), "linux-amd64") {
		t.Fatalf("flat linux elsewhere status = %d body=%s", w.Code, w.Body)
	}

	// The per-OS binary wins over the flat one.
	if err := os.WriteFile(filepath.Join(e.binDir, "agent-bin.exe"), []byte("flat"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := writeAgentBinary(e.binDir, "windows-amd64", "agent-bin.exe"); err != nil {
		t.Fatal(err)
	}
	w = e.do("GET", "/api/instances/sql-01/agent-bundle?os=windows", "", "")
	if got := string(bundleEntry(t, w, "agent-bin.exe")); got != fakeBinary {
		t.Fatalf("per-OS binary did not win: %q", got)
	}
}

func TestAgentDownloadsNameTheMissingPlatformBinary(t *testing.T) {
	e := newFactoryEnv(t)
	e.do("POST", "/api/instances", "application/json", validBody)
	// Only the Windows binary exists: Linux requests fail clearly.
	if err := writeAgentBinary(e.binDir, "windows-amd64", "agent-bin.exe"); err != nil {
		t.Fatal(err)
	}
	for _, sub := range []string{"agent-bundle", "agent-installer"} {
		w := e.do("GET", "/api/instances/sql-01/"+sub+"?os=linux", "", "")
		body := strings.ReplaceAll(w.Body.String(), `\\`, `\`)
		if w.Code != http.StatusServiceUnavailable || !strings.Contains(body, "linux/amd64") ||
			!strings.Contains(body, filepath.Join(e.binDir, "linux-amd64", "agent-bin")) {
			t.Fatalf("%s: status = %d body=%s", sub, w.Code, w.Body)
		}
	}
}
