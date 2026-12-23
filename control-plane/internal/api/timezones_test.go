package api_test

import (
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestTimezoneList(t *testing.T) {
	st := mustStore(t)
	now := time.Date(2026, 7, 1, 12, 0, 0, 0, time.UTC)
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken,
		api.WithClock(func() time.Time { return now }))
	if err := st.CreateSession(t.Context(), store.Session{
		TokenHash: auth.HashToken("viewer-token"), Username: "bob", DisplayName: "Bob", Role: auth.RoleViewer,
		CreatedAt: now, ExpiresAt: now.Add(time.Hour), LastSeenAt: now,
	}); err != nil {
		t.Fatal(err)
	}
	do := func(method, token string) *httptest.ResponseRecorder {
		r := httptest.NewRequest(method, "/api/timezones", nil)
		r.Host = "localhost:8080"
		if token != "" {
			r.Header.Set("Authorization", "Bearer "+token)
		}
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		return w
	}
	type zone struct {
		Name          string `json:"name"`
		OffsetSeconds int    `json:"offset_seconds"`
	}
	list := func() (map[string]int, []string) {
		t.Helper()
		w := do(http.MethodGet, "viewer-token")
		if w.Code != http.StatusOK {
			t.Fatalf("GET = %d %s", w.Code, w.Body)
		}
		var out []zone
		if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
			t.Fatal(err)
		}
		offsets, names := map[string]int{}, []string{}
		for _, z := range out {
			offsets[z.Name] = z.OffsetSeconds
			names = append(names, z.Name)
		}
		if !slices.IsSorted(names) || len(offsets) != len(names) {
			t.Fatalf("names are not sorted and unique: %v", names)
		}
		return offsets, names
	}

	offsets, names := list()
	// Offsets are those at the request time: New York is on summer time.
	for name, want := range map[string]int{"America/Tegucigalpa": -21600, "America/New_York": -14400, "Asia/Kolkata": 19800, "UTC": 0} {
		if got, ok := offsets[name]; !ok || got != want {
			t.Errorf("%s offset = %d (listed %v), want %d", name, got, ok, want)
		}
	}
	if strings.Contains(strings.Join(names, " "), "Asia/Calcutta") {
		t.Error("alias listed while not saved")
	}

	if w := do(http.MethodGet, ""); w.Code != http.StatusUnauthorized {
		t.Errorf("anonymous = %d", w.Code)
	}
	if w := do(http.MethodPost, testAdminToken); w.Code != http.StatusMethodNotAllowed || w.Header().Get("Allow") != http.MethodGet {
		t.Errorf("admin POST = %d allow %q", w.Code, w.Header().Get("Allow"))
	}
	if w := do(http.MethodPost, "viewer-token"); w.Code != http.StatusForbidden {
		t.Errorf("viewer POST = %d", w.Code)
	}

	// A saved alias is listed so a client can show the current choice.
	if err := st.SaveTimeZone(t.Context(), "Asia/Calcutta"); err != nil {
		t.Fatal(err)
	}
	offsets, after := list()
	if offsets["Asia/Calcutta"] != 19800 || len(after) != len(names)+1 {
		t.Errorf("saved alias: offset %d, %d names, want %d", offsets["Asia/Calcutta"], len(after), len(names)+1)
	}
	if err := st.SaveTimeZone(t.Context(), "Mars/Olympus"); err != nil {
		t.Fatal(err)
	}
	if _, after := list(); !slices.Equal(after, names) {
		t.Errorf("invalid saved value changed the list")
	}
}
