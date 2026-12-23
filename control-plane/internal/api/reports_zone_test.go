package api

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// zoneServer is an export server with a fixed clock: 2026-03-09 12:00 in
// New York, 10:00 in Tegucigalpa.
func zoneServer(t *testing.T) (*server, *store.Store) {
	t.Helper()
	s, st := exportServer(t)
	s.now = func() time.Time { return time.Date(2026, 3, 9, 16, 0, 0, 0, time.UTC) }
	return s, st
}

var zoneSeq uint64

func zoneEvent(t *testing.T, st *store.Store, id, instance string, at time.Time) {
	t.Helper()
	zoneSeq++
	err := st.Insert(context.Background(), store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance, Engine: "sql_server",
		Category: "admin", Action: "EXEC xp_cmdshell", Principal: "alice", Success: true,
		Severity: "info", SessionID: id, SequenceNo: zoneSeq, Raw: `{}`,
	})
	if err != nil {
		t.Fatalf("insert %s: %v", id, err)
	}
}

func zoneGet(t *testing.T, s *server, h http.HandlerFunc, target string) map[string]any {
	t.Helper()
	w := httptest.NewRecorder()
	h(w, httptest.NewRequest(http.MethodGet, target, nil))
	if w.Code != http.StatusOK {
		t.Fatalf("GET %s = %d %s", target, w.Code, w.Body)
	}
	var out map[string]any
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func TestReportRangeAndTimezone(t *testing.T) {
	s, st := zoneServer(t)
	zoneEvent(t, st, "now", "i1", time.Date(2026, 3, 9, 14, 0, 0, 0, time.UTC))
	zoneEvent(t, st, "yesterday", "i1", time.Date(2026, 3, 8, 15, 0, 0, 0, time.UTC))
	zoneEvent(t, st, "yesterday-late", "i1", time.Date(2026, 3, 8, 20, 0, 0, 0, time.UTC))
	const q = "range=today&timezone=America/New_York"
	wantRange := map[string]any{
		"from": "2026-03-09T04:00:00Z", "to": "2026-03-09T16:00:00Z",
		"previous_from": "2026-03-08T05:00:00Z", "previous_to": "2026-03-08T16:00:00Z",
		"timezone":   "America/New_York",
		"from_local": "2026-03-09T00:00:00-04:00", "to_local": "2026-03-09T12:00:00-04:00",
		"previous_from_local": "2026-03-08T00:00:00-05:00", "previous_to_local": "2026-03-08T12:00:00-04:00",
	}
	for name, c := range map[string]struct {
		h      http.HandlerFunc
		target string
	}{
		"principal": {s.handleReportPrincipal, "/api/reports/principal?principal=alice&" + q},
		"instance":  {s.handleReportInstance, "/api/reports/instance?" + q},
		"risk":      {s.handleReportRisk, "/api/reports/risk?preset=xp_cmdshell_use&" + q},
	} {
		t.Run(name, func(t *testing.T) {
			rep := zoneGet(t, s, c.h, c.target)
			if fmt.Sprint(rep["range"]) != fmt.Sprint(wantRange) {
				t.Fatalf("range = %v, want %v", rep["range"], wantRange)
			}
			if trends, ok := rep["trends"].(map[string]any); ok {
				day := trends["day"].([]any)[0].(map[string]any)
				if day["t"] != "2026-03-09T00:00:00-04:00" || day["end"] != "2026-03-10T00:00:00-04:00" {
					t.Fatalf("day bucket = %v", day)
				}
				if prev := trends["previous"].(map[string]any); prev["total"] != float64(1) {
					t.Fatalf("previous = %v, want the event before 12:00 only", prev)
				}
			}
		})
	}
	// from/to keep UTC bounds; only the zone is added, defaulting to Tegucigalpa.
	rep := zoneGet(t, s, s.handleReportInstance, "/api/reports/instance?from=2026-03-09T00:00:00Z&to=2026-03-10T00:00:00Z")
	rng := rep["range"].(map[string]any)
	if rng["from"] != "2026-03-09T00:00:00Z" || rng["previous_from"] != "2026-03-08T00:00:00Z" || rng["timezone"] != "America/Tegucigalpa" {
		t.Fatalf("range = %v", rng)
	}
}

func TestReportRangeRejected(t *testing.T) {
	s, _ := zoneServer(t)
	for target, want := range map[string]string{
		"kind=principal&principal=alice&range=today&from=2026-02-01": "range cannot be combined with from or to",
		"kind=instance&range=1y":                                     "range must be one of today, 7d, 30d",
		"kind=instance&range=today&timezone=Nope/No":                 "timezone must be a valid IANA time zone",
		"kind=trends&range=7d&to=2026-02-01":                         "range cannot be combined with from or to",
		"kind=risk&preset=xp_cmdshell_use&range=7d&timezone=Local":   "timezone must be a valid IANA time zone",
	} {
		w := exportRequest(t, s, "/api/reports/export?format=csv&"+target)
		var out map[string]string
		_ = json.Unmarshal(w.Body.Bytes(), &out)
		if w.Code != http.StatusBadRequest || out["error"] != want {
			t.Errorf("%s = %d %s, want 400 %q", target, w.Code, w.Body, want)
		}
	}
}

func TestReportExportUsesZone(t *testing.T) {
	s, st := zoneServer(t)
	zoneEvent(t, st, "late", "i1", time.Date(2026, 3, 9, 3, 30, 0, 0, time.UTC))
	s.now = func() time.Time { return time.Date(2026, 3, 9, 3, 45, 0, 0, time.UTC) } // Mar 8 23:45 in New York
	const q = "&format=csv&range=today&timezone=America/New_York"

	w := exportRequest(t, s, "/api/reports/export?kind=principal&principal=alice"+q)
	if w.Code != http.StatusOK {
		t.Fatalf("export = %d %s", w.Code, w.Body)
	}
	if cd := w.Header().Get("Content-Disposition"); cd != `attachment; filename="principal-2026-03-08-2026-03-08.csv"` {
		t.Fatalf("Content-Disposition = %q", cd)
	}
	sec := parseCSVSections(t, w.Body.Bytes())
	const at = "2026-03-08T23:30:00-04:00"
	for _, c := range [][2]string{
		{sectionValue(t, sec["Informe"], "desde"), "2026-03-08T00:00:00-05:00"},
		{sectionValue(t, sec["Informe"], "hasta"), "2026-03-08T23:45:00-04:00"},
		{sectionValue(t, sec["Informe"], "periodo_anterior_desde"), "2026-03-07T00:00:00-05:00"},
		{sectionValue(t, sec["Informe"], "zona_horaria"), "America/New_York"},
		{sectionValue(t, sec["Resumen"], "Primer evento"), at},
		{sectionValue(t, sec["Resumen"], "Último evento"), at},
		{sec["Por instancia"][1][3], at},
		{sec["Tendencias por día"][1][0], "2026-03-08T00:00:00-05:00"},
		{sec["Tendencias por hora"][1][0], "2026-03-08T23:00:00-04:00"},
	} {
		if c[0] != c[1] {
			t.Errorf("exported %q, want %q", c[0], c[1])
		}
	}
	for _, name := range []string{"Acciones principales (Top 10)", "Objetos principales (Top 10)", "Bases de datos principales (Top 10)", "Hosts de cliente principales (Top 10)"} {
		if _, ok := sec[name]; !ok {
			t.Errorf("missing section %q in %v", name, sec)
		}
	}
	risk := parseCSVSections(t, exportRequest(t, s, "/api/reports/export?kind=risk&preset=xp_cmdshell_use"+q).Body.Bytes())
	if got := risk["Filas de riesgo"][1][1]; got != at {
		t.Errorf("risk date = %q, want %q", got, at)
	}
	inst := parseCSVSections(t, exportRequest(t, s, "/api/reports/export?kind=instance"+q).Body.Bytes())
	for _, name := range []string{"Principales usuarios (Top 10)", "Objetos principales (Top 10)", "Fallos por usuario (Top 10)", "Fallos por acción (Top 10)"} {
		if _, ok := inst[name]; !ok {
			t.Errorf("missing section %q", name)
		}
	}
}

func TestReportByInstanceTruncationVisible(t *testing.T) {
	s, st := zoneServer(t)
	at := time.Date(2026, 3, 9, 14, 0, 0, 0, time.UTC)
	const target = "/api/reports/principal?principal=alice&range=today"
	zoneEvent(t, st, "e0", "i000", at)
	rep := zoneGet(t, s, s.handleReportPrincipal, target)
	if rep["by_instance_total"] != float64(1) || rep["by_instance_truncated"] != false {
		t.Fatalf("untruncated = %v %v", rep["by_instance_total"], rep["by_instance_truncated"])
	}
	for i := 1; i <= store.ReportByInstanceLimit; i++ {
		zoneEvent(t, st, fmt.Sprint("e", i), fmt.Sprintf("i%03d", i), at)
	}
	rep = zoneGet(t, s, s.handleReportPrincipal, target)
	if rep["by_instance_total"] != float64(101) || rep["by_instance_truncated"] != true {
		t.Fatalf("truncated = %v %v", rep["by_instance_total"], rep["by_instance_truncated"])
	}
	w := exportRequest(t, s, "/api/reports/export?kind=principal&format=csv&principal=alice&range=today")
	sec := parseCSVSections(t, w.Body.Bytes())
	if rows := sec["Por instancia (truncado: 100 de 101)"]; len(rows) != 101 {
		t.Fatalf("truncated section rows = %d in %s", len(rows), w.Body)
	}
}
