package api

import (
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestReportExportEnglish(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	s.lang = i18n.EN
	if _, err := st.CreateReportDecision(t.Context(), store.ReportDecision{
		Scope: "principal", Subject: "alice", Status: "requiere_accion", Comment: "revisar", Author: "ana",
		CreatedAt: time.Date(2026, 2, 2, 18, 0, 0, 123456789, time.UTC),
	}); err != nil {
		t.Fatal(err)
	}
	text := pdfText(t, s, "kind=principal&principal=alice&instance=i1&"+exportWindow)
	assertText(t, text, []string{
		"SQL Audit · User report",
		"Period: 2026-01-31 18:00:00 to 2026-02-01 18:00:00",
		"Previous period: 2026-01-30 18:00:00 to 2026-01-31 18:00:00",
		"Time zone: America/Tegucigalpa",
		"Filters: User: alice; Instance: i1",
		"generated 2026-02-03 09:04:05",
		"SQL Audit · i1 · Page 1 of",
		"Summary", "Total events", "Successful logins", "Failed logins", "Permissions", "Admin",
		"First event", "Last event", "By category", "Category", "Events",
		"Top 10 actions", "Action", "Top 10 objects",
		"Top 10 databases", "Database", "Top 10 client hosts", "Host",
		"By instance", "Instance", "Previous period", "Metric", "Change",
		"Latest decision", "Status", "Needs action", "Comment", "Author", "Date",
	}, []string{"Informe", "Periodo", "Página", "generado", "Resumen", "Inicios de sesión", "Última", "Usuario:", "Instancia:"})

	// CSV keeps machine values but localizes the human-readable headings.
	w := exportRequest(t, s, "/api/reports/export?kind=principal&format=csv&principal=alice&"+exportWindow)
	sections := parseCSVSections(t, w.Body.Bytes())
	if _, ok := sections["Report"]; !ok {
		t.Fatalf("CSV has no Report section: %v", sections)
	}
	if got := sectionValue(t, sections["Report"], "type"); got != "principal" {
		t.Errorf("CSV metadata type = %q, want principal", got)
	}
	summary := sections["Summary"]
	if len(summary) == 0 || strings.Join(summary[0], "|") != "Metric|Value" {
		t.Errorf("CSV summary header = %v", summary)
	}
	if got := sectionValue(t, sections["Summary"], "Total events"); got != strconv.FormatInt(summaryTotal(s, t), 10) {
		t.Errorf("CSV total events = %q", got)
	}
	byCategory := sections["By category"]
	if len(byCategory) == 0 || strings.Join(byCategory[0], "|") != "Category|Events" {
		t.Errorf("CSV category header = %v", byCategory)
	}
	if _, ok := sections["Top 10 client hosts"]; !ok {
		t.Errorf("CSV lacks English client hosts section: %v", sections)
	}
	if _, ok := sections["Acciones principales (Top 10)"]; ok {
		t.Errorf("CSV kept Spanish section name: %v", sections)
	}
}

func TestReportExportRiskEnglish(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	s.lang = i18n.EN
	text := pdfText(t, s, "kind=risk&preset=xp_cmdshell_use&"+exportWindow)
	assertText(t, text, []string{
		"SQL Audit · Activity to review report",
		"Query: xp_cmdshell use",
		"Activity to review",
		"Risk summary", "Total matches", "Row limit", "Rows included",
		"Reason", "The statement",
	}, []string{"Informe", "Consulta:", "Resumen de riesgo", "La sentencia", "Acción"})

	w := exportRequest(t, s, "/api/reports/export?kind=risk&format=csv&preset=xp_cmdshell_use&"+exportWindow)
	sections := parseCSVSections(t, w.Body.Bytes())
	if got := sectionValue(t, sections["Risk summary"], "Total matches"); got != "1" {
		t.Errorf("CSV risk total = %q, want 1", got)
	}
	rows := sections["Risk rows"]
	if len(rows) == 0 || strings.Join(rows[0], "|") != "ID|Date|Instance|Principal|Host|Object|Action|Reason" {
		t.Errorf("CSV risk header = %v", rows)
	}
}

func TestReasonESStaysSpanishUnderEnglish(t *testing.T) {
	s, st := exportServer(t)
	seedExportEvents(t, st)
	s.lang = i18n.EN
	rep, err := s.loadRiskReport(t.Context(), map[string][]string{
		"preset": {"xp_cmdshell_use"}, "from": {"2026-02-01T00:00:00Z"}, "to": {"2026-02-02T00:00:00Z"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(rep.Rows) == 0 || rep.Rows[0].ReasonES != "La sentencia menciona xp_cmdshell" {
		t.Fatalf("rows = %+v, want reason_es in Spanish", rep.Rows)
	}
}

func summaryTotal(s *server, t *testing.T) int64 {
	t.Helper()
	rep, err := s.loadPrincipalReport(t.Context(), map[string][]string{
		"principal": {"alice"}, "from": {"2026-02-01T00:00:00Z"}, "to": {"2026-02-02T00:00:00Z"},
	})
	if err != nil {
		t.Fatal(err)
	}
	return rep.Summary.Total
}
