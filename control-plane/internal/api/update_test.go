package api_test

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/update"
	"github.com/sqlaudit/control-plane/internal/version"
)

func newUpdateHandler(t *testing.T, current string, status update.Status) http.Handler {
	t.Helper()
	prev := version.Version
	version.Version = current
	t.Cleanup(func() { version.Version = prev })
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return withToken(api.NewHandler(st, log, testAdminToken, api.WithUpdateStatus(func() update.Status {
		return status
	})))
}

func TestUpdateEndpoint(t *testing.T) {
	checked := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	tests := []struct {
		name          string
		current       string
		status        update.Status
		wantLatest    string
		wantAvailable bool
		wantCheckedAt string
		wantError     string
	}{
		{
			name: "newer signed release", current: "0.1.6",
			status:     update.Status{LatestVersion: "0.1.7", CheckedAt: checked},
			wantLatest: "0.1.7", wantAvailable: true, wantCheckedAt: "2026-02-01T09:00:00Z",
		},
		{
			name: "equal", current: "0.1.6",
			status:     update.Status{LatestVersion: "0.1.6", CheckedAt: checked},
			wantLatest: "0.1.6", wantAvailable: false, wantCheckedAt: "2026-02-01T09:00:00Z",
		},
		{
			name: "older", current: "0.1.6",
			status:     update.Status{LatestVersion: "0.1.5", CheckedAt: checked},
			wantLatest: "0.1.5", wantAvailable: false, wantCheckedAt: "2026-02-01T09:00:00Z",
		},
		{
			name: "leading v on latest", current: "0.1.6",
			status:     update.Status{LatestVersion: "v0.1.7", CheckedAt: checked},
			wantLatest: "v0.1.7", wantAvailable: true, wantCheckedAt: "2026-02-01T09:00:00Z",
		},
		{
			name: "dev current", current: "dev",
			status:     update.Status{LatestVersion: "0.1.7", CheckedAt: checked},
			wantLatest: "0.1.7", wantAvailable: false, wantCheckedAt: "2026-02-01T09:00:00Z",
		},
		{
			name: "dev latest", current: "0.1.6",
			status:     update.Status{LatestVersion: "dev", CheckedAt: checked},
			wantLatest: "dev", wantAvailable: false, wantCheckedAt: "2026-02-01T09:00:00Z",
		},
		{
			name: "unparsable latest", current: "0.1.6",
			status:     update.Status{LatestVersion: "latest", CheckedAt: checked},
			wantLatest: "latest", wantAvailable: false, wantCheckedAt: "2026-02-01T09:00:00Z",
		},
		{
			name: "error never offers update", current: "0.1.6",
			status:     update.Status{LatestVersion: "0.1.7", CheckedAt: checked, Err: "verify latest.json: bad signature"},
			wantLatest: "0.1.7", wantAvailable: false, wantCheckedAt: "2026-02-01T09:00:00Z", wantError: "verify latest.json: bad signature",
		},
		{
			name: "checked_at is rendered in UTC", current: "0.1.6",
			status: update.Status{
				LatestVersion: "0.1.7",
				CheckedAt:     time.Date(2026, 2, 1, 9, 0, 0, 0, time.FixedZone("CST", -6*3600)),
			},
			wantLatest: "0.1.7", wantAvailable: true, wantCheckedAt: "2026-02-01T15:00:00Z",
		},
		{
			name: "never checked", current: "0.1.6",
			status: update.Status{},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			h := newUpdateHandler(t, tt.current, tt.status)
			rec := get(t, h, "/api/update")
			if rec.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
			}
			var body map[string]any
			if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
				t.Fatalf("decode %s: %v", rec.Body.String(), err)
			}
			if len(body) != 5 {
				t.Fatalf("response has %d fields, want exactly 5: %s", len(body), rec.Body.String())
			}
			if body["current_version"] != tt.current {
				t.Errorf("current_version = %#v, want %q", body["current_version"], tt.current)
			}
			if body["latest_version"] != tt.wantLatest {
				t.Errorf("latest_version = %#v, want %q", body["latest_version"], tt.wantLatest)
			}
			if body["update_available"] != tt.wantAvailable {
				t.Errorf("update_available = %#v, want %v", body["update_available"], tt.wantAvailable)
			}
			if body["checked_at"] != tt.wantCheckedAt {
				t.Errorf("checked_at = %#v, want %q", body["checked_at"], tt.wantCheckedAt)
			}
			if body["error"] != tt.wantError {
				t.Errorf("error = %#v, want %q", body["error"], tt.wantError)
			}
			for _, forbidden := range []string{"key_id", "signature", "installer", "sha256", "manifest"} {
				if _, ok := body[forbidden]; ok {
					t.Errorf("response exposes %q: %s", forbidden, rec.Body.String())
				}
			}
		})
	}
}

func TestUpdateEndpointMethodNotAllowed(t *testing.T) {
	h := newUpdateHandler(t, "0.1.6", update.Status{})
	req := httptest.NewRequest(http.MethodPost, "/api/update", nil)
	req.Host = "127.0.0.1:8080"
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusMethodNotAllowed {
		t.Fatalf("status = %d, want 405; body %s", rec.Code, rec.Body.String())
	}
	if got := rec.Header().Get("Allow"); got != http.MethodGet {
		t.Fatalf("Allow = %q, want GET", got)
	}
}

func newUpdateApplyHandler(t *testing.T, current string, applier *update.Applier) http.Handler {
	t.Helper()
	prev := version.Version
	version.Version = current
	t.Cleanup(func() { version.Version = prev })
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return withToken(api.NewHandler(st, log, testAdminToken, api.WithUpdateApplier(applier)))
}

func postUpdateApply(h http.Handler) *httptest.ResponseRecorder {
	req := httptest.NewRequest(http.MethodPost, "/api/update/apply", nil)
	req.Host = "127.0.0.1:8080"
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	return rec
}

func TestUpdateApplyAcceptedInvokesLauncherOnceAfterResponse(t *testing.T) {
	body := []byte("installer bytes")
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write(body)
	}))
	defer srv.Close()
	sum := sha256.Sum256(body)
	launches := 0
	var rec *httptest.ResponseRecorder
	applier := &update.Applier{
		Status: func() update.Status {
			return update.Status{
				LatestVersion:   "0.1.7",
				Installer:       "setup.exe",
				InstallerSHA256: hex.EncodeToString(sum[:]),
				InstallerURL:    srv.URL + "/setup.exe",
				CheckedAt:       t0,
			}
		},
		DataDir: t.TempDir(),
		Client:  srv.Client(),
		Launch: func(string) error {
			launches++
			// The installer stops controld, so the 202 must already be written.
			if rec.Code != http.StatusAccepted {
				t.Errorf("launcher ran with response code %d, want 202", rec.Code)
			}
			return nil
		},
	}
	h := newUpdateApplyHandler(t, "0.1.6", applier)
	rec = httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodPost, "/api/update/apply", nil)
	req.Host = "127.0.0.1:8080"
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusAccepted {
		t.Fatalf("status = %d, want 202; body %s", rec.Code, rec.Body.String())
	}
	var got map[string]any
	if err := json.Unmarshal(rec.Body.Bytes(), &got); err != nil {
		t.Fatalf("decode %s: %v", rec.Body.String(), err)
	}
	if len(got) != 2 || got["target_version"] != "0.1.7" || got["status"] != "applying" {
		t.Fatalf("body = %s, want exactly target_version 0.1.7 and status applying", rec.Body.String())
	}
	if launches != 1 {
		t.Fatalf("launcher calls = %d, want exactly 1", launches)
	}
}

func TestUpdateApplyWithoutOfferedUpdateConflicts(t *testing.T) {
	for name, applier := range map[string]*update.Applier{
		"not configured": nil,
		"nothing offered": {
			Status: func() update.Status {
				return update.Status{LatestVersion: "0.1.6", CheckedAt: t0}
			},
			DataDir: t.TempDir(),
		},
	} {
		t.Run(name, func(t *testing.T) {
			h := newUpdateApplyHandler(t, "0.1.6", applier)
			rec := postUpdateApply(h)
			if rec.Code != http.StatusConflict {
				t.Fatalf("status = %d, want 409; body %s", rec.Code, rec.Body.String())
			}
			if got := strings.TrimSpace(rec.Body.String()); got != `{"error":"no update available"}` {
				t.Fatalf("body = %s", got)
			}
		})
	}
}

func TestUpdateApplyConcurrentRequestConflicts(t *testing.T) {
	body := []byte("installer bytes")
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write(body)
	}))
	defer srv.Close()
	sum := sha256.Sum256(body)
	started := make(chan struct{})
	release := make(chan struct{})
	launches := 0
	applier := &update.Applier{
		Status: func() update.Status {
			return update.Status{
				LatestVersion:   "0.1.7",
				Installer:       "setup.exe",
				InstallerSHA256: hex.EncodeToString(sum[:]),
				InstallerURL:    srv.URL + "/setup.exe",
				CheckedAt:       t0,
			}
		},
		DataDir: t.TempDir(),
		Client:  srv.Client(),
		Launch: func(string) error {
			launches++
			close(started)
			<-release
			return nil
		},
	}
	h := newUpdateApplyHandler(t, "0.1.6", applier)
	first := httptest.NewRecorder()
	done := make(chan struct{})
	go func() {
		defer close(done)
		req := httptest.NewRequest(http.MethodPost, "/api/update/apply", nil)
		req.Host = "127.0.0.1:8080"
		h.ServeHTTP(first, req)
	}()
	<-started
	second := postUpdateApply(h)
	if second.Code != http.StatusConflict {
		t.Fatalf("concurrent status = %d, want 409; body %s", second.Code, second.Body.String())
	}
	close(release)
	<-done
	if first.Code != http.StatusAccepted {
		t.Fatalf("first status = %d, want 202; body %s", first.Code, first.Body.String())
	}
	if launches != 1 {
		t.Fatalf("launcher calls = %d, want exactly 1", launches)
	}
}

func TestUpdateApplyMethodNotAllowed(t *testing.T) {
	h := newUpdateApplyHandler(t, "0.1.6", nil)
	req := httptest.NewRequest(http.MethodGet, "/api/update/apply", nil)
	req.Host = "127.0.0.1:8080"
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusMethodNotAllowed {
		t.Fatalf("status = %d, want 405; body %s", rec.Code, rec.Body.String())
	}
	if got := rec.Header().Get("Allow"); got != http.MethodPost {
		t.Fatalf("Allow = %q, want POST", got)
	}
}

func TestUpdateEndpointLastApply(t *testing.T) {
	setup := func(t *testing.T, log string) http.Handler {
		t.Helper()
		dir := t.TempDir()
		if log != "" {
			if err := os.MkdirAll(filepath.Join(dir, "logs"), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(dir, "logs", update.SetupLogName), []byte(log), 0o644); err != nil {
				t.Fatal(err)
			}
		}
		st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
		if err != nil {
			t.Fatalf("open store: %v", err)
		}
		t.Cleanup(func() { _ = st.Close() })
		log2 := slog.New(slog.NewTextHandler(io.Discard, nil))
		return withToken(api.NewHandler(st, log2, testAdminToken, api.WithDataDir(dir), api.WithUpdateStatus(func() update.Status {
			return update.Status{LatestVersion: "0.1.7"}
		})))
	}
	decode := func(t *testing.T, h http.Handler) map[string]any {
		t.Helper()
		rec := get(t, h, "/api/update")
		if rec.Code != http.StatusOK {
			t.Fatalf("status = %d, body %s", rec.Code, rec.Body.String())
		}
		var body map[string]any
		if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil {
			t.Fatal(err)
		}
		return body
	}

	t.Run("failed apply is reported with its reason", func(t *testing.T) {
		body := decode(t, setup(t, "2026-12-18 11:55:56 [FAIL] cannot copy a to b: os error 32\n2026-12-18 11:55:57 [FAIL] result: failed\n"))
		if len(body) != 6 {
			t.Fatalf("want five fields plus last_apply: %v", body)
		}
		last, ok := body["last_apply"].(map[string]any)
		if !ok || last["result"] != "failed" || last["error"] != "cannot copy a to b: os error 32" || last["at"] == "" {
			t.Fatalf("last_apply = %#v", body["last_apply"])
		}
	})
	t.Run("ok apply has no error key", func(t *testing.T) {
		body := decode(t, setup(t, "2026-12-18 11:55:57 [OK] result: success\n"))
		last, ok := body["last_apply"].(map[string]any)
		if !ok || last["result"] != "ok" {
			t.Fatalf("last_apply = %#v", body["last_apply"])
		}
		if _, has := last["error"]; has {
			t.Fatalf("ok result must omit error: %v", last)
		}
	})
	t.Run("unknown result omits last_apply", func(t *testing.T) {
		for _, log := range []string{"", "2026-12-18 11:55:57 [INFO] older installer\n"} {
			body := decode(t, setup(t, log))
			if len(body) != 5 {
				t.Fatalf("want exactly five fields: %v", body)
			}
		}
	})
}
