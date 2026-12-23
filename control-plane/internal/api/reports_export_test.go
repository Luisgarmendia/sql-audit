package api

import (
	"bytes"
	"context"
	"encoding/csv"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const exportWindow = "from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z"

// exportServer builds the API server with a real store, without the auth
// middleware, so the export handler can be exercised directly.
func exportServer(t *testing.T) (*server, *store.Store) {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return &server{store: st, log: slog.New(slog.NewTextHandler(io.Discard, nil))}, st
}

func exportStr(v string) *string { return &v }

func seedExportEvents(t *testing.T, st *store.Store) {
	t.Helper()
	ctx := context.Background()
	at := func(min int) time.Time { return time.Date(2026, 2, 1, 9, min, 0, 0, time.UTC) }
	events := []store.Event{
		{ID: "e1", OccurredAt: at(0), ReceivedAt: at(0), InstanceID: "i1", DatabaseName: exportStr("db1"),
			Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice",
			ClientHost: exportStr("10.0.0.1"), Success: false, Severity: "high", SessionID: "s1", SequenceNo: 1, Raw: `{"n":1}`},
		{ID: "e2", OccurredAt: at(1), ReceivedAt: at(1), InstanceID: "i1", DatabaseName: exportStr("db2"),
			Engine: "sql_server", Category: "ddl", Action: "CREATE_TABLE", Principal: "bob",
			ObjectName: exportStr("dbo.t"), Success: true, Severity: "info", SessionID: "s2", SequenceNo: 2, Raw: `{"n":2}`},
		{ID: "e3", OccurredAt: at(2), ReceivedAt: at(2), InstanceID: "i1",
			Engine: "sql_server", Category: "login", Action: "LOGIN_SUCCESS", Principal: "alice",
			ClientHost: exportStr("10.0.0.2"), Success: true, Severity: "info", SessionID: "s3", SequenceNo: 3, Raw: `{"n":3}`},
		{ID: "e4", OccurredAt: at(3), ReceivedAt: at(3), InstanceID: "i2", DatabaseName: exportStr("db1"),
			Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "carol",
			ClientHost: exportStr("10.0.0.3"), Success: false, Severity: "high", SessionID: "s4", SequenceNo: 1, Raw: `{"n":4}`},
		{ID: "e5", OccurredAt: at(4), ReceivedAt: at(4), InstanceID: "i1",
			Engine: "sql_server", Category: "admin", Action: "EXEC xp_cmdshell", Principal: "bob",
			Statement: exportStr("EXEC xp_cmdshell 'dir'"), Success: true, Severity: "info", SessionID: "s5", SequenceNo: 5, Raw: `{"n":5}`},
	}
	for _, e := range events {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
}

func exportRequest(t *testing.T, s *server, target string) *httptest.ResponseRecorder {
	t.Helper()
	w := httptest.NewRecorder()
	s.handleReportExport(w, httptest.NewRequest(http.MethodGet, target, nil))
	return w
}

// parseCSVSections splits a CSV export into its "# <name>" sections, keeping
// each section's header row as its first record.
func parseCSVSections(t *testing.T, body []byte) map[string][][]string {
	t.Helper()
	r := csv.NewReader(bytes.NewReader(body))
	r.FieldsPerRecord = -1
	records, err := r.ReadAll()
	if err != nil {
		t.Fatalf("CSV does not parse: %v\n%s", err, body)
	}
	out := map[string][][]string{}
	cur := ""
	for _, rec := range records {
		if len(rec) == 1 && strings.HasPrefix(rec[0], "# ") {
			cur = strings.TrimPrefix(rec[0], "# ")
			out[cur] = nil
			continue
		}
		if len(rec) == 0 || cur == "" {
			continue
		}
		out[cur] = append(out[cur], rec)
	}
	return out
}

func sectionValue(t *testing.T, rows [][]string, key string) string {
	t.Helper()
	for _, row := range rows {
		if len(row) >= 2 && row[0] == key {
			return row[1]
		}
	}
	t.Fatalf("section has no %q row: %v", key, rows)
	return ""
}

func TestReportExportCSVEqualsScreen(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	ctx := context.Background()
	filters := url.Values{"principal": {"alice"}, "from": {"2026-02-01T00:00:00Z"}, "to": {"2026-02-02T00:00:00Z"}}

	rep, err := s.loadPrincipalReport(ctx, filters)
	if err != nil {
		t.Fatalf("load principal report: %v", err)
	}
	w := exportRequest(t, s, "/api/reports/export?kind=principal&format=csv&"+filters.Encode())
	if w.Code != http.StatusOK {
		t.Fatalf("export = %d %s", w.Code, w.Body)
	}
	if ct := w.Header().Get("Content-Type"); ct != "text/csv; charset=utf-8" {
		t.Fatalf("Content-Type = %q", ct)
	}
	if cd := w.Header().Get("Content-Disposition"); cd != `attachment; filename="principal-2026-02-01-2026-02-02.csv"` {
		t.Fatalf("Content-Disposition = %q", cd)
	}
	sections := parseCSVSections(t, w.Body.Bytes())
	if got := sectionValue(t, sections["Resumen"], "Total de eventos"); got != strconv.FormatInt(rep.Summary.Total, 10) {
		t.Fatalf("CSV total = %q, screen total = %d", got, rep.Summary.Total)
	}
	if got := sectionValue(t, sections["Por categoría"], "login"); got != strconv.FormatInt(rep.Summary.ByCategory["login"], 10) {
		t.Fatalf("CSV login = %q, screen = %d", got, rep.Summary.ByCategory["login"])
	}
	actions := sections["Acciones principales (Top 10)"]
	if len(actions) != len(rep.TopActions)+1 {
		t.Fatalf("CSV actions = %v, screen = %v", actions, rep.TopActions)
	}
	for i, row := range rep.TopActions {
		if actions[i+1][0] != row.Value || actions[i+1][1] != strconv.FormatInt(row.Count, 10) {
			t.Fatalf("CSV action %d = %v, screen = %+v", i, actions[i+1], row)
		}
	}
	if !strings.Contains(w.Body.String(), "principal=alice") {
		t.Fatal("CSV does not carry the principal filter")
	}
}

func TestReportExportRiskCSVEqualsScreen(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	filters := url.Values{"preset": {"xp_cmdshell_use"}, "from": {"2026-02-01T00:00:00Z"}, "to": {"2026-02-02T00:00:00Z"}}
	rep, err := s.loadRiskReport(context.Background(), filters)
	if err != nil {
		t.Fatalf("load risk report: %v", err)
	}
	if rep.Total != 1 {
		t.Fatalf("seeded risk total = %d, want 1", rep.Total)
	}
	w := exportRequest(t, s, "/api/reports/export?kind=risk&format=csv&"+filters.Encode())
	if w.Code != http.StatusOK {
		t.Fatalf("export = %d %s", w.Code, w.Body)
	}
	sections := parseCSVSections(t, w.Body.Bytes())
	if got := sectionValue(t, sections["Resumen de riesgo"], "Total de coincidencias"); got != strconv.Itoa(rep.Total) {
		t.Fatalf("CSV risk total = %q, screen = %d", got, rep.Total)
	}
	rows := sections["Filas de riesgo"]
	if len(rows) != len(rep.Rows)+1 {
		t.Fatalf("CSV risk rows = %d, screen = %d", len(rows)-1, len(rep.Rows))
	}
	if rows[1][0] != rep.Rows[0].EventID || rows[1][3] != rep.Rows[0].Principal {
		t.Fatalf("CSV risk row = %v, screen = %+v", rows[1], rep.Rows[0])
	}
}

func TestReportExportPDF(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	w := exportRequest(t, s, "/api/reports/export?kind=principal&format=pdf&principal=alice&"+exportWindow)
	if w.Code != http.StatusOK {
		t.Fatalf("export = %d %s", w.Code, w.Body)
	}
	if ct := w.Header().Get("Content-Type"); ct != "application/pdf" {
		t.Fatalf("Content-Type = %q", ct)
	}
	if cd := w.Header().Get("Content-Disposition"); cd != `attachment; filename="principal-2026-02-01-2026-02-02.pdf"` {
		t.Fatalf("Content-Disposition = %q", cd)
	}
	body := w.Body.Bytes()
	if !bytes.HasPrefix(body, []byte("%PDF-1.4\n")) || !bytes.HasSuffix(body, []byte("%%EOF\n")) {
		t.Fatalf("not a PDF 1.4 file: %q ... %q", body[:8], body[len(body)-8:])
	}
	if !bytes.Contains(body, []byte("SQL Audit \xB7 Informe principal")) {
		t.Fatal("PDF does not contain the title")
	}
	if !bytes.Contains(body, []byte("Rango:")) || !bytes.Contains(body, []byte("Filtros: principal=alice")) {
		t.Fatal("PDF does not contain the range and filters line")
	}
}

func TestReportExportKindsAndFormats(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	targets := []string{
		"/api/reports/export?kind=principal&format=csv&principal=alice&" + exportWindow,
		"/api/reports/export?kind=instance&format=csv&" + exportWindow,
		"/api/reports/export?kind=risk&format=csv&preset=brute_force_success&" + exportWindow,
		"/api/reports/export?kind=trends&format=csv&" + exportWindow,
		"/api/reports/export?kind=instance&format=pdf&instance=i1&" + exportWindow,
		"/api/reports/export?kind=risk&format=pdf&preset=xp_cmdshell_use&" + exportWindow,
		"/api/reports/export?kind=trends&format=pdf&" + exportWindow,
	}
	for _, target := range targets {
		w := exportRequest(t, s, target)
		if w.Code != http.StatusOK {
			t.Fatalf("GET %s = %d %s", target, w.Code, w.Body)
		}
		if w.Body.Len() == 0 {
			t.Fatalf("GET %s returned an empty body", target)
		}
	}
}

func TestReportExportValidation(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	before, total, err := st.QueryEvents(context.Background(), store.EventFilter{From: time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC), To: time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC)})
	if err != nil || len(before) != total {
		t.Fatalf("count events: %d/%d %v", len(before), total, err)
	}
	tests := []struct{ name, target, want string }{
		{"missing kind", "/api/reports/export?format=csv&" + exportWindow, "kind must be one of principal, instance, risk, trends"},
		{"bad kind", "/api/reports/export?kind=events&format=csv&" + exportWindow, "kind must be one of principal, instance, risk, trends"},
		{"missing format", "/api/reports/export?kind=principal&" + exportWindow, "format must be csv or pdf"},
		{"bad format", "/api/reports/export?kind=principal&format=xlsx&" + exportWindow, "format must be csv or pdf"},
		{"missing principal", "/api/reports/export?kind=principal&format=csv&" + exportWindow, "principal is required"},
		{"missing from", "/api/reports/export?kind=principal&format=csv&principal=alice&to=2026-02-02T00:00:00Z", "from is required"},
		{"reversed range", "/api/reports/export?kind=instance&format=csv&from=2026-02-02T00:00:00Z&to=2026-02-01T00:00:00Z", "to must be after from"},
		{"unknown parameter", "/api/reports/export?kind=principal&format=csv&principal=alice&" + exportWindow + "&bogus=1", "unknown parameter: bogus"},
		{"risk filter on trends", "/api/reports/export?kind=trends&format=csv&preset=xp_cmdshell_use&" + exportWindow, "unknown parameter: preset"},
		{"missing preset", "/api/reports/export?kind=risk&format=csv&" + exportWindow, "preset must be one of brute_force_success, off_hours_permission_change, ddl_by_non_dba, first_access_sensitive, xp_cmdshell_use"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			w := exportRequest(t, s, tt.target)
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
	after, total, err := st.QueryEvents(context.Background(), store.EventFilter{From: time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC), To: time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC)})
	if err != nil || len(after) != len(before) || total != len(before) {
		t.Fatalf("events changed after rejected exports: %d -> %d (%v)", len(before), len(after), err)
	}
}
