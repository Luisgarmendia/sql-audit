package reports

import (
	"bytes"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

func TestLabelsLangEnglish(t *testing.T) {
	tests := []struct {
		name string
		got  string
		want string
	}{
		{"category login", CategoryLabelLang(i18n.EN, "login"), "Login"},
		{"category ddl", CategoryLabelLang(i18n.EN, "ddl"), "DDL"},
		{"category dml", CategoryLabelLang(i18n.EN, "dml"), "DML"},
		{"category permission", CategoryLabelLang(i18n.EN, "permission"), "Permissions"},
		{"category admin", CategoryLabelLang(i18n.EN, "admin"), "Admin"},
		{"unknown category", CategoryLabelLang(i18n.EN, "other"), "other"},
		{"preset brute", PresetLabelLang(i18n.EN, "brute_force_success"), "Success after brute force"},
		{"preset off hours", PresetLabelLang(i18n.EN, "off_hours_permission_change"), "Off-hours permission change"},
		{"preset non dba", PresetLabelLang(i18n.EN, "ddl_by_non_dba"), "DDL by non-DBA"},
		{"preset sensitive", PresetLabelLang(i18n.EN, "first_access_sensitive"), "First access to sensitive data"},
		{"preset xp", PresetLabelLang(i18n.EN, "xp_cmdshell_use"), "xp_cmdshell use"},
		{"unknown preset", PresetLabelLang(i18n.EN, "nope"), "nope"},
		{"decision reviewed", DecisionLabelLang(i18n.EN, "revisado"), "Reviewed"},
		{"decision justified", DecisionLabelLang(i18n.EN, "justificado"), "Justified"},
		{"decision action", DecisionLabelLang(i18n.EN, "requiere_accion"), "Needs action"},
		{"unknown decision", DecisionLabelLang(i18n.EN, "x"), "x"},
		{"one failure", ReasonLabelLang(i18n.EN, "1 failed login(s) within 5 minutes before"), "1 failed login in the previous 5 minutes"},
		{"failures", ReasonLabelLang(i18n.EN, "4 failed login(s) within 5 minutes before"), "4 failed logins in the previous 5 minutes"},
		{"off hours reason", ReasonLabelLang(i18n.EN, "Sat 23:15 America/Tegucigalpa outside Mon-Fri 08:00-18:00"), "Sat 23:15, outside Mon-Fri 08:00-18:00"},
		{"ddl reason", ReasonLabelLang(i18n.EN, "DDL by non-DBA principal"), "DDL by a non-DBA principal"},
		{"table reason", ReasonLabelLang(i18n.EN, "first access to sensitive table dbo.Pagos"), "First access to sensitive table dbo.Pagos"},
		{"statement reason", ReasonLabelLang(i18n.EN, "xp_cmdshell referenced in statement"), "The statement references xp_cmdshell"},
		{"action reason", ReasonLabelLang(i18n.EN, "xp_cmdshell action"), "xp_cmdshell action"},
		{"unknown reason", ReasonLabelLang(i18n.EN, "something else"), "something else"},
	}
	for _, tt := range tests {
		if tt.got != tt.want {
			t.Errorf("%s = %q, want %q", tt.name, tt.got, tt.want)
		}
	}
}

func TestWritePDFEnglish(t *testing.T) {
	doc := PDFDocument{
		Lang:      i18n.EN,
		Title:     "SQL Audit · User report",
		Subtitle:  []string{"Period: 2026-02-01 to 2026-02-02"},
		Sections:  []Section{{Name: "Summary", Header: []string{"Metric", "Value"}}},
		Instance:  "evodb",
		Generated: time.Date(2026, 12, 24, 12, 0, 0, 0, time.UTC),
	}
	var buf bytes.Buffer
	if err := WritePDF(&buf, doc); err != nil {
		t.Fatalf("WritePDF: %v", err)
	}
	pdf := buf.Bytes()
	for _, want := range []string{
		"generated 2026-12-24 12:00:00",
		"No data in this period.",
		"SQL Audit · evodb · Page 1 of 1 · generated 2026-12-24 12:00:00",
	} {
		if !bytes.Contains(pdf, winAnsi(want)) {
			t.Errorf("PDF lacks %q", want)
		}
	}
	for _, unwanted := range []string{"generado ", "Sin datos", "Página"} {
		if bytes.Contains(pdf, winAnsi(unwanted)) {
			t.Errorf("PDF still contains Spanish %q", unwanted)
		}
	}
}

func TestIsNumericEnglishNew(t *testing.T) {
	if !isNumeric("new") {
		t.Error("isNumeric(\"new\") = false, want true for English change cells")
	}
	if !isNumeric("nuevo") {
		t.Error("isNumeric(\"nuevo\") = false, want true for Spanish change cells")
	}
}
