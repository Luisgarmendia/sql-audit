package api_test

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
)

func writeRunFile(path string, data []byte) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	return os.WriteFile(path, data, 0o644)
}

type maintenanceJSON struct {
	ID         string  `json:"id"`
	InstanceID *string `json:"instance_id"`
	StartsAt   string  `json:"starts_at"`
	EndsAt     string  `json:"ends_at"`
	Note       string  `json:"note"`
	CreatedBy  string  `json:"created_by"`
	CreatedAt  string  `json:"created_at"`
	Active     bool    `json:"active"`
}

func TestMaintenanceWindowsAPICRUDAndActive(t *testing.T) {
	now := time.Date(2026, 3, 1, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	seedTestInstance(t, st, "i1")
	viewer := viewerToken(t, st)
	if w := doAuth(h, "GET", "/api/maintenance-windows", "", "Bearer "+viewer); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("viewer list = %d %s", w.Code, w.Body)
	}
	create := `{"starts_at":"2026-03-01T10:00:00Z","ends_at":"2026-03-01T12:00:00Z","note":"patching"}`
	if w := doAuth(h, "POST", "/api/maintenance-windows", create, "Bearer "+viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer create = %d %s", w.Code, w.Body)
	}
	w := doAuth(h, "POST", "/api/maintenance-windows", create, "Bearer "+testAdminToken)
	if w.Code != http.StatusCreated {
		t.Fatalf("create global = %d %s", w.Code, w.Body)
	}
	g := decode[maintenanceJSON](t, w)
	if g.ID == "" || g.InstanceID != nil || g.Note != "patching" || !g.Active || g.CreatedBy == "" ||
		g.StartsAt != "2026-03-01T10:00:00Z" || g.EndsAt != "2026-03-01T12:00:00Z" {
		t.Fatalf("global = %+v", g)
	}
	w = doAuth(h, "POST", "/api/maintenance-windows", `{"instance_id":"i1","starts_at":"2026-03-01T12:00:00Z","ends_at":"2026-03-01T13:00:00Z","note":""}`, "Bearer "+testAdminToken)
	if w.Code != http.StatusCreated {
		t.Fatalf("create instance = %d %s", w.Code, w.Body)
	}
	inst := decode[maintenanceJSON](t, w)
	if inst.InstanceID == nil || *inst.InstanceID != "i1" || inst.Active {
		t.Fatalf("instance = %+v", inst)
	}
	for _, bad := range []string{
		`{"starts_at":"2026-03-01T10:00:00Z","ends_at":"2026-03-01T10:00:00Z"}`,
		`{"starts_at":"2026-03-01T11:00:00Z","ends_at":"2026-03-01T10:00:00Z"}`,
		`{"starts_at":"bad","ends_at":"2026-03-01T10:00:00Z"}`,
		`{"starts_at":"2026-03-01T10:00:00Z"}`,
		`{"starts_at":"2026-03-01T10:00:00Z","ends_at":"2026-03-01T12:00:00Z","bogus":1}`,
	} {
		if w := doAuth(h, "POST", "/api/maintenance-windows", bad, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
			t.Errorf("bad create %s = %d %s", bad, w.Code, w.Body)
		}
	}
	// Boundary: starts inclusive, ends exclusive.
	for _, tc := range []struct {
		at     time.Time
		active bool
	}{
		{time.Date(2026, 3, 1, 9, 59, 59, 0, time.UTC), false},
		{time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC), true},
		{time.Date(2026, 3, 1, 11, 59, 59, 0, time.UTC), true},
		{time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC), false},
	} {
		now = tc.at
		w := doAuth(h, "GET", "/api/maintenance-windows", "", "Bearer "+viewer)
		if w.Code != http.StatusOK {
			t.Fatalf("list = %d %s", w.Code, w.Body)
		}
		var list []maintenanceJSON
		if err := json.Unmarshal(w.Body.Bytes(), &list); err != nil {
			t.Fatal(err)
		}
		found := false
		for _, item := range list {
			if item.ID == g.ID {
				found = true
				if item.Active != tc.active {
					t.Errorf("at %s active = %v, want %v", tc.at, item.Active, tc.active)
				}
			}
		}
		if !found {
			t.Fatalf("window missing from list at %s", tc.at)
		}
	}
	now = time.Date(2026, 3, 1, 10, 30, 0, 0, time.UTC)
	w = doAuth(h, "PUT", "/api/maintenance-windows/"+g.ID, `{"note":"extended","ends_at":"2026-03-01T13:00:00Z"}`, "Bearer "+testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("update = %d %s", w.Code, w.Body)
	}
	up := decode[maintenanceJSON](t, w)
	if up.Note != "extended" || up.EndsAt != "2026-03-01T13:00:00Z" || up.StartsAt != g.StartsAt || up.InstanceID != nil {
		t.Fatalf("updated = %+v", up)
	}
	if w := doAuth(h, "PUT", "/api/maintenance-windows/"+g.ID, `{"ends_at":"2026-03-01T09:00:00Z"}`, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
		t.Fatalf("invalid update = %d %s", w.Code, w.Body)
	}
	if w := doAuth(h, "PUT", "/api/maintenance-windows/nope", `{"note":"x"}`, "Bearer "+testAdminToken); w.Code != http.StatusNotFound {
		t.Fatalf("unknown update = %d %s", w.Code, w.Body)
	}
	if w := doAuth(h, "DELETE", "/api/maintenance-windows/"+g.ID, "", "Bearer "+viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer delete = %d %s", w.Code, w.Body)
	}
	if w := doAuth(h, "DELETE", "/api/maintenance-windows/"+g.ID, "", "Bearer "+testAdminToken); w.Code != http.StatusNoContent {
		t.Fatalf("delete = %d %s", w.Code, w.Body)
	}
	if w := doAuth(h, "DELETE", "/api/maintenance-windows/"+g.ID, "", "Bearer "+testAdminToken); w.Code != http.StatusNotFound {
		t.Fatalf("delete again = %d %s", w.Code, w.Body)
	}
	_ = time.Now
}
