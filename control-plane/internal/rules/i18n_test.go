package rules

import (
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestNotificationEnglish(t *testing.T) {
	n := Notification{
		Lang:        i18n.EN,
		Rule:        store.AlarmRule{Name: "failed logins", Threshold: 5, WindowSeconds: 300},
		GroupKey:    `{"principal":"alice","instance_id":"inst-1"}`,
		EventCount:  7,
		OpenedAt:    time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC),
		IncidentID:  "inc-1",
		IncidentURL: "https://c.example.com/?incident=inc-1&view=alarms",
		Lines:       []string{"- failed logins"},
	}
	if got, want := emailSubject(n), `[SQL Audit] CRITICAL · failed logins · {"principal":"alice","instance_id":"inst-1"} #inc-1`; got != want {
		t.Fatalf("subject = %q, want %q", got, want)
	}
	html := renderEmailHTML(n)
	for _, want := range []string{
		`<html lang="en">`, "CRITICAL", "Events", "Open", "inc-1",
		"≥ 5 events / window 300s", "Reasons", "Open in console",
		"SQL Audit · automatic notification",
	} {
		if !strings.Contains(html, want) {
			t.Errorf("html lacks %q:\n%s", want, html)
		}
	}
	for _, unwanted := range []string{"CRÍTICO", "Abrir en la consola", "Motivos", "notificación automática", `<html lang="es">`, "eventos"} {
		if strings.Contains(html, unwanted) {
			t.Errorf("html still contains Spanish %q:\n%s", unwanted, html)
		}
	}
}

func TestHealthNotificationEnglish(t *testing.T) {
	n := Notification{
		Lang:     i18n.EN,
		Rule:     store.AlarmRule{Name: "audit_health"},
		GroupKey: "inst-1",
		Subject:  "Audit health of inst-1: WARNING",
		Lines:    []string{"Instance: inst-1", "Status: warning", "- audit disabled"},
		OpenedAt: time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC),
	}
	if got, want := emailSubject(n), "[SQL Audit] WARNING · inst-1"; got != want {
		t.Fatalf("subject = %q, want %q", got, want)
	}
	html := renderEmailHTML(n)
	for _, want := range []string{"#b54708", "WARNING", "Audit health · inst-1", "Reasons", "audit disabled"} {
		if !strings.Contains(html, want) {
			t.Errorf("html lacks %q:\n%s", want, html)
		}
	}
	if strings.Contains(html, "Salud de la auditoría") || strings.Contains(html, "ADVERTENCIA") {
		t.Errorf("html still contains Spanish:\n%s", html)
	}
}
