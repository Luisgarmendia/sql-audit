package api_test

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
)

const reportWindow = "from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z"

func decodeJSONMap(t *testing.T, body []byte) map[string]any {
	t.Helper()
	var out map[string]any
	if err := json.Unmarshal(body, &out); err != nil {
		t.Fatalf("decode %s: %v", body, err)
	}
	return out
}

func TestReportEndpointsAuthAndDecisions(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	now := time.Now().UTC()
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", now)

	for _, target := range []string{
		"/api/reports/principal?principal=alice&" + reportWindow,
		"/api/reports/instance?instance=i1&" + reportWindow,
		"/api/reports/risk?preset=xp_cmdshell_use&" + reportWindow,
		"/api/reports/decisions",
	} {
		if w := bearerReq(h, http.MethodGet, target, "", viewer); w.Code != http.StatusOK {
			t.Fatalf("viewer GET %s = %d %s, want 200", target, w.Code, w.Body)
		}
		if w := bearerReq(h, http.MethodGet, target, "", ""); w.Code != http.StatusUnauthorized {
			t.Fatalf("anonymous GET %s = %d, want 401", target, w.Code)
		}
	}

	body := `{"scope":"principal","subject":"alice","status":"requiere_accion","comment":"  check this  "}`
	if w := bearerReq(h, http.MethodPost, "/api/reports/decisions", body, viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer POST decision = %d %s, want 403", w.Code, w.Body)
	}
	w := bearerReq(h, http.MethodPost, "/api/reports/decisions", body, testAdminToken)
	if w.Code != http.StatusCreated {
		t.Fatalf("admin POST decision = %d %s, want 201", w.Code, w.Body)
	}
	created := decodeJSONMap(t, w.Body.Bytes())
	id, _ := created["id"].(string)
	if id == "" || created["comment"] != "check this" || created["author"] != "token de administrador" {
		t.Fatalf("created decision = %+v", created)
	}

	w = bearerReq(h, http.MethodGet, "/api/reports/decisions?scope=principal&subject=alice&pending=true", "", viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("list decisions = %d %s", w.Code, w.Body)
	}
	list := decodeJSONMap(t, w.Body.Bytes())
	if list["total"].(float64) != 1 {
		t.Fatalf("list decisions = %+v, want one pending", list)
	}

	w = bearerReq(h, http.MethodGet, "/api/reports/principal?principal=alice&"+reportWindow, "", viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("principal report after decision = %d %s", w.Code, w.Body)
	}
	rep := decodeJSONMap(t, w.Body.Bytes())
	latest, _ := rep["latest_decision"].(map[string]any)
	if latest == nil || latest["id"] != id || latest["status"] != "requiere_accion" {
		t.Fatalf("latest decision = %+v, want %s", rep["latest_decision"], id)
	}

	if w := bearerReq(h, http.MethodDelete, "/api/reports/decisions/"+id, "", viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer DELETE decision = %d, want 403", w.Code)
	}
	if w := bearerReq(h, http.MethodDelete, "/api/reports/decisions/"+id, "", testAdminToken); w.Code != http.StatusNoContent {
		t.Fatalf("admin DELETE decision = %d %s, want 204", w.Code, w.Body)
	}
	if w := bearerReq(h, http.MethodDelete, "/api/reports/decisions/"+id, "", testAdminToken); w.Code != http.StatusNotFound {
		t.Fatalf("delete again = %d, want 404", w.Code)
	}
}

func TestReportValidationErrors(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	before := len(get(t, h, "/api/events?limit=500&from=2026-01-01T00:00:00Z&to=2027-01-01T00:00:00Z").Body.String())

	tests := []struct {
		name, target, want string
	}{
		{"missing from", "/api/reports/principal?principal=alice&to=2026-02-02T00:00:00Z", "from is required"},
		{"missing to", "/api/reports/principal?principal=alice&from=2026-02-01T00:00:00Z", "to is required"},
		{"missing principal", "/api/reports/principal?" + reportWindow, "principal is required"},
		{"bad principal glob", "/api/reports/principal?principal=a%01b&" + reportWindow, "principal must be a valid glob pattern"},
		{"reversed range", "/api/reports/principal?principal=alice&from=2026-02-02T00:00:00Z&to=2026-02-01T00:00:00Z", "to must be after from"},
		{"too long", "/api/reports/principal?principal=alice&from=2025-01-01&to=2026-02-01", "range must be at most 366 days"},
		{"bad date", "/api/reports/principal?principal=alice&from=yesterday&to=2026-02-01", "from must be RFC3339 or YYYY-MM-DD"},
		{"unknown parameter", "/api/reports/principal?principal=alice&" + reportWindow + "&limit=1", "unknown parameter: limit"},
		{"bad preset", "/api/reports/risk?preset=nope&" + reportWindow, "preset must be one of brute_force_success, off_hours_permission_change, ddl_by_non_dba, first_access_sensitive, xp_cmdshell_use"},
		{"missing preset", "/api/reports/risk?" + reportWindow, "preset must be one of brute_force_success, off_hours_permission_change, ddl_by_non_dba, first_access_sensitive, xp_cmdshell_use"},
		{"bad timezone", "/api/reports/risk?preset=off_hours_permission_change&timezone=Mars/Olympus&" + reportWindow, "timezone must be a valid IANA time zone"},
		{"unknown risk parameter", "/api/reports/risk?preset=xp_cmdshell_use&bogus=1&" + reportWindow, "unknown parameter: bogus"},
		{"unknown decision parameter", "/api/reports/decisions?bogus=1", "unknown parameter: bogus"},
		{"bad decision scope", "/api/reports/decisions?scope=database", "scope must be principal, instance or risk"},
		{"pending and status", "/api/reports/decisions?pending=true&status=revisado", "status and pending cannot be combined"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			w := get(t, h, tt.target)
			if w.Code != http.StatusBadRequest {
				t.Fatalf("GET %s = %d %s, want 400", tt.target, w.Code, w.Body)
			}
			var out struct {
				Error string `json:"error"`
			}
			if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil || out.Error != tt.want {
				t.Fatalf("error = %q (%v), want %q", out.Error, err, tt.want)
			}
		})
	}
	after := len(get(t, h, "/api/events?limit=500&from=2026-01-01T00:00:00Z&to=2027-01-01T00:00:00Z").Body.String())
	if before != after {
		t.Fatalf("events changed after rejected reports: %d -> %d", before, after)
	}

	// Invalid decisions are rejected and leave the list unchanged.
	for _, body := range []string{
		`{"scope":"database","subject":"alice","status":"revisado"}`,
		`{"scope":"principal","subject":"","status":"revisado"}`,
		`{"scope":"principal","subject":"alice","status":"open"}`,
		`{"scope":"principal","subject":"alice","status":"revisado","comment":"` + strings.Repeat("x", 2001) + `"}`,
	} {
		w := bearerReq(h, http.MethodPost, "/api/reports/decisions", body, testAdminToken)
		if w.Code != http.StatusBadRequest {
			t.Fatalf("POST %s = %d %s, want 400", body, w.Code, w.Body)
		}
	}
	list := get(t, h, "/api/reports/decisions")
	var page struct {
		Total int `json:"total"`
	}
	if err := json.Unmarshal(list.Body.Bytes(), &page); err != nil || page.Total != 0 {
		t.Fatalf("decisions after rejects = %+v, %v", page, err)
	}
}

func TestReportRiskAndInstanceShapes(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	for _, target := range []string{
		"/api/reports/risk?preset=brute_force_success&" + reportWindow,
		"/api/reports/risk?preset=off_hours_permission_change&timezone=UTC&" + reportWindow,
		"/api/reports/risk?preset=ddl_by_non_dba&dba=sa&" + reportWindow,
		"/api/reports/risk?preset=first_access_sensitive&" + reportWindow,
		"/api/reports/risk?preset=xp_cmdshell_use&" + reportWindow,
	} {
		w := get(t, h, target)
		if w.Code != http.StatusOK {
			t.Fatalf("GET %s = %d %s", target, w.Code, w.Body)
		}
		rep := decodeJSONMap(t, w.Body.Bytes())
		if rep["preset"] == nil || rep["rows"] == nil || rep["total"] == nil || rep["limit"].(float64) != 500 {
			t.Fatalf("risk response %s = %+v", target, rep)
		}
	}
	w := get(t, h, "/api/reports/instance?instance=i1&"+reportWindow)
	if w.Code != http.StatusOK {
		t.Fatalf("instance report = %d %s", w.Code, w.Body)
	}
	rep := decodeJSONMap(t, w.Body.Bytes())
	if rep["summary"] == nil || rep["trends"] == nil || rep["top_principals"] == nil {
		t.Fatalf("instance response = %+v", rep)
	}
}

// TestReportExportAuth pins the export route policy: anonymous requests are
// 401 and both the viewer and admin roles may download CSV and PDF.
func TestReportExportAuth(t *testing.T) {
	h, st := newTestHandler(t)
	seedStore(t, st)
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", time.Now().UTC())
	csvTarget := "/api/reports/export?kind=principal&format=csv&principal=alice&" + reportWindow
	pdfTarget := "/api/reports/export?kind=principal&format=pdf&principal=alice&" + reportWindow

	if w := bearerReq(h, http.MethodGet, csvTarget, "", ""); w.Code != http.StatusUnauthorized {
		t.Fatalf("anonymous export = %d %s, want 401", w.Code, w.Body)
	}
	for _, target := range []string{csvTarget, pdfTarget} {
		if w := bearerReq(h, http.MethodGet, target, "", viewer); w.Code != http.StatusOK {
			t.Fatalf("viewer GET %s = %d %s, want 200", target, w.Code, w.Body)
		}
		if w := bearerReq(h, http.MethodGet, target, "", testAdminToken); w.Code != http.StatusOK {
			t.Fatalf("admin GET %s = %d %s, want 200", target, w.Code, w.Body)
		}
	}
}
