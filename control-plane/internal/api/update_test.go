package api_test

import (
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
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
