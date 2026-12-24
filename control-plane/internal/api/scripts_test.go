package api_test

import (
	"context"
	"encoding/json"
	"github.com/sqlaudit/control-plane/internal/store"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
)

const scriptsBody = `{"name":"SQL 01","host":"db01.example","sql_username":"sa","sql_password":"` + apiPassword + `","categories":["login","dml"],"audit_path":"E:\\Audits\\*.sqlaudit"}`

func scriptsEnv(t *testing.T) factoryEnv {
	t.Helper()
	e := newFactoryEnv(t)
	if w := e.do("POST", "/api/instances", "application/json", scriptsBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
	return e
}

func TestScriptsList(t *testing.T) {
	e := scriptsEnv(t)
	w := e.do("GET", "/api/instances/sql-01/scripts", "", "")
	if w.Code != http.StatusOK || !strings.HasPrefix(w.Header().Get("Content-Type"), "application/json") {
		t.Fatalf("status = %d ct=%q body=%s", w.Code, w.Header().Get("Content-Type"), w.Body)
	}
	var got []struct {
		Name, Title, Description string
		Options                  []struct{ Key, Label, Type, Default string }
	}
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, s := range got {
		names = append(names, s.Name)
		if s.Title == "" || s.Description == "" {
			t.Errorf("script %s lacks title/description", s.Name)
		}
	}
	if strings.Join(names, ",") != "server-audit,server-spec,database-spec,agent-permissions,verify,rollback" {
		t.Errorf("names = %v", names)
	}
	if got[0].Options[1].Key != "max_size_mb" || got[0].Options[1].Type != "int" || got[0].Options[1].Default != "256" {
		t.Errorf("options = %+v", got[0].Options)
	}
	if !strings.Contains(w.Body.String(), `"default"`) || !strings.Contains(w.Body.String(), `"options":[`) {
		t.Errorf("json keys: %s", w.Body)
	}
	if w := e.do("GET", "/api/instances/nope/scripts", "", ""); w.Code != http.StatusNotFound {
		t.Errorf("unknown instance list = %d", w.Code)
	}
}

func TestScriptsEachScriptOK(t *testing.T) {
	e := scriptsEnv(t)
	for _, name := range []string{"server-audit", "server-spec", "database-spec", "agent-permissions", "verify", "rollback"} {
		w := e.do("GET", "/api/instances/sql-01/scripts/"+name+"?databases=AppDb", "", "")
		if w.Code != http.StatusOK {
			t.Fatalf("%s status = %d body=%s", name, w.Code, w.Body)
		}
		if ct := w.Header().Get("Content-Type"); ct != "text/plain; charset=utf-8" {
			t.Errorf("%s content-type = %q", name, ct)
		}
		if cd := w.Header().Get("Content-Disposition"); cd != "" {
			t.Errorf("%s has Content-Disposition without download: %q", name, cd)
		}
		if !strings.Contains(w.Body.String(), "sql-01") || !strings.Contains(w.Body.String(), "SET NOCOUNT ON;") {
			t.Errorf("%s body unexpected: %s", name, w.Body)
		}
		if strings.Contains(w.Body.String(), apiPassword) {
			t.Errorf("%s leaks the stored password", name)
		}
	}
	w := e.do("GET", "/api/instances/sql-01/scripts/server-audit", "", "")
	if !strings.Contains(w.Body.String(), `FILEPATH = N'E:\Audits\'`) {
		t.Errorf("audit path not used:\n%s", w.Body)
	}
	w = e.do("GET", "/api/instances/sql-01/scripts/server-audit?"+url.Values{"exclude_principals": {"NT SERVICE\\*"}, "max_size_mb": {"64"}}.Encode(), "", "")
	if strings.Contains(w.Body.String(), `NOT LIKE 'NT SERVICE\%'`) || !strings.Contains(w.Body.String(), "MAXSIZE = 64 MB") {
		t.Errorf("options not applied:\n%s", w.Body)
	}
}

func TestScriptsDownloadHeader(t *testing.T) {
	e := scriptsEnv(t)
	w := e.do("GET", "/api/instances/sql-01/scripts/verify?download=1", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d", w.Code)
	}
	if got := w.Header().Get("Content-Disposition"); got != `attachment; filename="sqlaudit-sql-01-verify.sql"` {
		t.Errorf("Content-Disposition = %q", got)
	}
	if w := e.do("GET", "/api/instances/sql-01/scripts/verify?download=0", "", ""); w.Header().Get("Content-Disposition") != "" {
		t.Error("download=0 must not attach")
	}
}

func TestScriptsErrors(t *testing.T) {
	e := scriptsEnv(t)
	cases := []struct {
		name, target string
		code         int
	}{
		{"unknown instance", "/api/instances/nope/scripts/verify", http.StatusNotFound},
		{"unknown script", "/api/instances/sql-01/scripts/nope", http.StatusNotFound},
		{"nested path", "/api/instances/sql-01/scripts/verify/x", http.StatusNotFound},
		{"bad int", "/api/instances/sql-01/scripts/server-audit?max_size_mb=abc", http.StatusBadRequest},
		{"bad identifier", "/api/instances/sql-01/scripts/database-spec?databases=" + url.QueryEscape("x]y"), http.StatusBadRequest},
		{"control chars", "/api/instances/sql-01/scripts/database-spec?databases=" + url.QueryEscape("a\nb"), http.StatusBadRequest},
		{"empty databases", "/api/instances/sql-01/scripts/database-spec", http.StatusBadRequest},
		{"bad category", "/api/instances/sql-01/scripts/server-spec?categories=zzz", http.StatusBadRequest},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			w := e.do("GET", c.target, "", "")
			if w.Code != c.code {
				t.Fatalf("status = %d body=%s", w.Code, w.Body)
			}
			if !strings.HasPrefix(w.Header().Get("Content-Type"), "application/json") || !strings.Contains(w.Body.String(), `"error"`) {
				t.Errorf("not a JSON error: %q %s", w.Header().Get("Content-Type"), w.Body)
			}
		})
	}
	if w := e.do("POST", "/api/instances/sql-01/scripts/verify", "application/json", "{}"); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("POST status = %d", w.Code)
	}
}

func TestScriptsRequireAuthAndLoopbackHost(t *testing.T) {
	e := scriptsEnv(t)
	raw := api.NewHandlerWithFactory(e.st, slog.New(slog.NewTextHandler(io.Discard, nil)), api.FactoryDeps{Store: e.st}, testAdminToken)
	for _, target := range []string{"/api/instances/sql-01/scripts", "/api/instances/sql-01/scripts/verify"} {
		r := httptest.NewRequest("GET", target, nil)
		r.Host = "localhost:8080"
		w := httptest.NewRecorder()
		raw.ServeHTTP(w, r)
		if w.Code != http.StatusUnauthorized {
			t.Errorf("%s unauthenticated = %d", target, w.Code)
		}
		r = httptest.NewRequest("GET", target, nil)
		r.Host = "evil.example"
		w = httptest.NewRecorder()
		e.h.ServeHTTP(w, r)
		if w.Code != http.StatusForbidden {
			t.Errorf("%s bad host = %d", target, w.Code)
		}
	}
}

func TestScriptsServerAuditIgnoresExclusions(t *testing.T) {
	e := scriptsEnv(t)
	ctx := context.Background()
	inst := "sql-01"
	for _, r := range []store.ExclusionRule{
		{Scope: "global", Field: "principal", Pattern: "svc_*", Enabled: true},
		{Scope: "instance", InstanceID: &inst, Field: "database", Pattern: "tempdb", Enabled: true},
		{Scope: "global", Field: "principal", Pattern: "disabled*", Enabled: false},
		{Scope: "global", Field: "action", Pattern: "SELECT", Enabled: true},
	} {
		if _, err := e.st.CreateExclusion(ctx, r, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	w := e.do("GET", "/api/instances/sql-01/scripts/server-audit?exclude_principals=NT+SERVICE%5C*", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := w.Body.String()
	code := stripSQLComments(body)
	for _, leaked := range []string{"svc_", "tempdb", "NT SERVICE", "WHERE server_principal_name", "ALTER SERVER AUDIT [SqlAuditPlatform] WHERE", "ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE"} {
		if strings.Contains(code, leaked) {
			t.Errorf("server-audit wrote or managed an exclusion (%q):\n%s", leaked, body)
		}
	}
	for _, want := range []string{
		"SELECT predicate FROM sys.server_audits WHERE name = N'SqlAuditPlatform'",
		"ALTER SERVER AUDIT [SqlAuditPlatform] WHERE <su filtro>;",
		"ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE;",
	} {
		if !strings.Contains(body, want) {
			t.Errorf("missing guidance %q:\n%s", want, body)
		}
	}
	// Other scripts are unchanged by exclusions.
	if w := e.do("GET", "/api/instances/sql-01/scripts/verify", "", ""); w.Code != http.StatusOK || strings.Contains(w.Body.String(), "svc[_]") {
		t.Errorf("verify status=%d body=%s", w.Code, w.Body)
	}
}

func stripSQLComments(s string) string {
	var b strings.Builder
	for _, l := range strings.Split(s, "\n") {
		if !strings.HasPrefix(strings.TrimSpace(l), "--") {
			b.WriteString(l + "\n")
		}
	}
	return b.String()
}
