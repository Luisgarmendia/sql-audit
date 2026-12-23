package api_test

import (
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

const timezonePath = "/api/settings/timezone"

type timezoneBody struct {
	Timezone    string `json:"timezone"`
	OffsetsFrom string `json:"offsets_from"`
	OffsetsTo   string `json:"offsets_to"`
	Periods     []struct {
		From          string `json:"from"`
		OffsetSeconds int    `json:"offset_seconds"`
		Abbreviation  string `json:"abbreviation"`
	} `json:"periods"`
}

func tzRequest(h http.Handler, method, token, body string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, timezonePath, strings.NewReader(body))
	r.Host = "localhost:8080"
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func tzGet(t *testing.T, h http.Handler, token string) timezoneBody {
	t.Helper()
	w := tzRequest(h, http.MethodGet, token, "")
	if w.Code != http.StatusOK {
		t.Fatalf("GET = %d %s", w.Code, w.Body)
	}
	var out timezoneBody
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func TestTimezoneSetting(t *testing.T) {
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
	stored := func() string {
		v, err := st.LoadTimeZone(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		return v
	}

	got := tzGet(t, h, "viewer-token")
	if got.Timezone != "America/Tegucigalpa" || got.OffsetsFrom != "2000-01-01T00:00:00Z" || got.OffsetsTo != "2029-01-01T00:00:00Z" {
		t.Fatalf("default = %+v", got)
	}
	if len(got.Periods) != 3 || got.Periods[1].From != "2006-05-07T06:00:00Z" || got.Periods[1].OffsetSeconds != -18000 || got.Periods[1].Abbreviation != "CDT" {
		t.Fatalf("periods = %+v", got.Periods)
	}

	for name, c := range map[string]struct {
		method, token, body string
		status              int
	}{
		"anonymous read":  {http.MethodGet, "", "", http.StatusUnauthorized},
		"anonymous write": {http.MethodPut, "", `{"timezone":"UTC"}`, http.StatusUnauthorized},
		"viewer write":    {http.MethodPut, "viewer-token", `{"timezone":"UTC"}`, http.StatusForbidden},
		"delete":          {http.MethodDelete, testAdminToken, "", http.StatusMethodNotAllowed},
		"unknown zone":    {http.MethodPut, testAdminToken, `{"timezone":"Mars/Olympus"}`, http.StatusBadRequest},
		"empty":           {http.MethodPut, testAdminToken, `{"timezone":" "}`, http.StatusBadRequest},
		"missing":         {http.MethodPut, testAdminToken, `{}`, http.StatusBadRequest},
		"host zone":       {http.MethodPut, testAdminToken, `{"timezone":"Local"}`, http.StatusBadRequest},
		"unknown field":   {http.MethodPut, testAdminToken, `{"timezone":"UTC","x":1}`, http.StatusBadRequest},
	} {
		w := tzRequest(h, c.method, c.token, c.body)
		if w.Code != c.status {
			t.Errorf("%s = %d %s, want %d", name, w.Code, w.Body, c.status)
		}
		if v := stored(); v != "" {
			t.Fatalf("%s stored %q", name, v)
		}
	}
	w := tzRequest(h, http.MethodPut, testAdminToken, `{"timezone":"Mars/Olympus"}`)
	if want := `{"error":"timezone must be a valid IANA time zone"}`; strings.TrimSpace(w.Body.String()) != want {
		t.Errorf("error body = %s, want %s", w.Body, want)
	}

	w = tzRequest(h, http.MethodPut, testAdminToken, `{"timezone":"Asia/Kolkata"}`)
	if w.Code != http.StatusOK || !strings.Contains(w.Body.String(), `"timezone":"Asia/Kolkata"`) {
		t.Fatalf("PUT = %d %s", w.Code, w.Body)
	}
	if v := stored(); v != "Asia/Kolkata" {
		t.Fatalf("stored = %q", v)
	}
	got = tzGet(t, h, "viewer-token")
	if got.Timezone != "Asia/Kolkata" || len(got.Periods) != 1 || got.Periods[0].OffsetSeconds != 19800 {
		t.Fatalf("after PUT = %+v", got)
	}

	if err := st.SaveTimeZone(t.Context(), "Mars/Olympus"); err != nil {
		t.Fatal(err)
	}
	if got := tzGet(t, h, testAdminToken); got.Timezone != "America/Tegucigalpa" {
		t.Fatalf("invalid stored value = %+v", got)
	}
}
