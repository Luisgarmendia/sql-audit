package health_test

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestMonitorNotifiesNewHealthReasons(t *testing.T) {
	e := newMonitorEnv(t)
	e.channel()
	degraded := "2 de 5 reglas aplican; reintento en 10 min"
	e.report(with(func(a *store.AuditHealth) {
		a.DegradedMessage = ptr(degraded)
		a.OldestFileUnixMs = ptr(e.now.Add(-10 * time.Hour).UnixMilli())
		a.NewestEventAt = ptr(e.now.Add(-6 * time.Hour))
	}))
	if err := e.monitor("").Check(context.Background()); err != nil {
		t.Fatal(err)
	}
	if got := e.fake.count(); got != 1 {
		t.Fatalf("notifications = %d, want 1", got)
	}
	e.fake.mu.Lock()
	lines := strings.Join(e.fake.sent[0].Lines, "\n")
	status := e.fake.sent[0].Subject
	e.fake.mu.Unlock()
	if !strings.Contains(status, "WARN") || !strings.Contains(lines, degraded) || !strings.Contains(lines, "Cobertura de auditoría: ~10.0 h") {
		t.Fatalf("notification status=%q lines=%q, want both new reasons", status, lines)
	}
}
