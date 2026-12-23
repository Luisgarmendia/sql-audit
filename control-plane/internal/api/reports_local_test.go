package api

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func pick(t *testing.T, v any, path ...any) any {
	t.Helper()
	for _, key := range path {
		switch k := key.(type) {
		case string:
			v = v.(map[string]any)[k]
		case int:
			v = v.([]any)[k]
		}
	}
	return v
}

func savedDecision(t *testing.T, st *store.Store) {
	t.Helper()
	from, to := time.Date(2026, 3, 8, 5, 0, 0, 0, time.UTC), time.Date(2026, 3, 9, 4, 0, 0, 0, time.UTC)
	_, err := st.CreateReportDecision(context.Background(), store.ReportDecision{
		Scope: "principal", Subject: "alice", Status: "revisado", Author: "ana",
		RangeFrom: &from, RangeTo: &to, CreatedAt: time.Date(2026, 3, 9, 15, 0, 0, 0, time.UTC),
	})
	if err != nil {
		t.Fatal(err)
	}
}

// New York springs forward on 2026-03-08, so both offsets appear.
func TestReportLocalTimes(t *testing.T) {
	s, st := zoneServer(t)
	zoneEvent(t, st, "now", "i1", time.Date(2026, 3, 9, 14, 0, 0, 500_000_000, time.UTC))
	savedDecision(t, st)
	const q = "range=today&timezone=America/New_York"
	const at = "2026-03-09T10:00:00.5-04:00"

	principal := zoneGet(t, s, s.handleReportPrincipal, "/api/reports/principal?principal=alice&"+q)
	instance := zoneGet(t, s, s.handleReportInstance, "/api/reports/instance?"+q)
	risk := zoneGet(t, s, s.handleReportRisk, "/api/reports/risk?preset=xp_cmdshell_use&"+q)
	for name, rep := range map[string]map[string]any{"principal": principal, "instance": instance, "risk": risk} {
		for key, want := range map[string]string{
			"from": "2026-03-09T04:00:00Z", "from_local": "2026-03-09T00:00:00-04:00",
			"to_local":            "2026-03-09T12:00:00-04:00",
			"previous_from_local": "2026-03-08T00:00:00-05:00",
			"previous_to_local":   "2026-03-08T12:00:00-04:00",
		} {
			if got := pick(t, rep, "range", key); got != want {
				t.Errorf("%s range.%s = %v, want %s", name, key, got, want)
			}
		}
	}
	for _, c := range []struct {
		got  any
		want string
	}{
		{pick(t, principal, "summary", "first_seen_local"), at},
		{pick(t, principal, "summary", "last_seen_local"), at},
		{pick(t, principal, "summary", "first_seen"), "2026-03-09T14:00:00.5Z"},
		{pick(t, principal, "by_instance", 0, "first_seen_local"), at},
		{pick(t, principal, "by_instance", 0, "last_seen_local"), at},
		{pick(t, instance, "summary", "first_seen_local"), at},
		{pick(t, risk, "rows", 0, "occurred_at_local"), at},
		{pick(t, risk, "rows", 0, "occurred_at"), "2026-03-09T14:00:00.5Z"},
		{pick(t, principal, "latest_decision", "created_at_local"), "2026-03-09T11:00:00-04:00"},
		{pick(t, principal, "latest_decision", "created_at"), "2026-03-09T15:00:00Z"},
		{pick(t, principal, "latest_decision", "range_from_local"), "2026-03-08T00:00:00-05:00"},
		{pick(t, principal, "latest_decision", "range_to_local"), "2026-03-09T00:00:00-04:00"},
	} {
		if c.got != c.want {
			t.Errorf("got %v, want %s", c.got, c.want)
		}
	}

	plain := zoneGet(t, s, s.handleReportDecisions, "/api/reports/decisions")
	raw, _ := json.Marshal(plain)
	if strings.Contains(string(raw), "_local") {
		t.Errorf("decisions without timezone = %s, want no local fields", raw)
	}
	for target, want := range map[string]string{
		"timezone=America/New_York": "2026-03-09T11:00:00-04:00",
		"timezone=":                 "2026-03-09T09:00:00-06:00",
	} {
		list := zoneGet(t, s, s.handleReportDecisions, "/api/reports/decisions?"+target)
		if got := pick(t, list, "items", 0, "created_at_local"); got != want {
			t.Errorf("%s created_at_local = %v, want %s", target, got, want)
		}
	}
	w := exportRequestTo(s.handleReportDecisions, "/api/reports/decisions?timezone=Local")
	if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), "timezone must be a valid IANA time zone") {
		t.Errorf("bad decisions zone = %d %s", w.Code, w.Body)
	}
}

func TestReportLocalDays(t *testing.T) {
	s, st := zoneServer(t)
	for id, at := range map[string]time.Time{
		"before": time.Date(2026, 3, 8, 4, 59, 59, 0, time.UTC),
		"first":  time.Date(2026, 3, 8, 5, 0, 0, 0, time.UTC),
		"last":   time.Date(2026, 3, 9, 3, 59, 59, 0, time.UTC),
		"after":  time.Date(2026, 3, 9, 4, 0, 0, 0, time.UTC),
	} {
		zoneEvent(t, st, id, "i1", at)
	}
	const q = "from_day=2026-03-08&to_day=2026-03-08&timezone=America/New_York"
	for name, c := range map[string]struct {
		h      http.HandlerFunc
		target string
		total  []any
	}{
		"principal": {s.handleReportPrincipal, "/api/reports/principal?principal=alice&" + q, []any{"summary", "total"}},
		"instance":  {s.handleReportInstance, "/api/reports/instance?" + q, []any{"summary", "total"}},
		"risk":      {s.handleReportRisk, "/api/reports/risk?preset=xp_cmdshell_use&" + q, []any{"total"}},
	} {
		rep := zoneGet(t, s, c.h, c.target)
		// The spring-forward day lasts 23 hours; the previous one 24.
		for key, want := range map[string]string{
			"from": "2026-03-08T05:00:00Z", "to": "2026-03-09T04:00:00Z",
			"previous_from": "2026-03-07T05:00:00Z", "previous_to": "2026-03-08T05:00:00Z",
		} {
			if got := pick(t, rep, "range", key); got != want {
				t.Errorf("%s range.%s = %v, want %s", name, key, got, want)
			}
		}
		if got := pick(t, rep, c.total...); got != float64(2) {
			t.Errorf("%s total = %v, want 2", name, got)
		}
	}
	// Date-only from and to keep meaning UTC days.
	rep := zoneGet(t, s, s.handleReportInstance, "/api/reports/instance?from=2026-03-08&to=2026-03-08&timezone=America/New_York")
	if pick(t, rep, "range", "from") != "2026-03-08T00:00:00Z" || pick(t, rep, "range", "to") != "2026-03-09T00:00:00Z" {
		t.Errorf("from/to range = %v", rep["range"])
	}

	// East of Greenwich the UTC date of the first bound is the day before.
	for _, zone := range []string{"America/New_York", "Asia/Kolkata"} {
		w := exportRequest(t, s, "/api/reports/export?kind=instance&format=csv&from_day=2026-03-07&to_day=2026-03-08&timezone="+zone)
		if cd := w.Header().Get("Content-Disposition"); cd != `attachment; filename="instance-2026-03-07-2026-03-08.csv"` {
			t.Errorf("%s export = %d %q %s", zone, w.Code, cd, w.Body)
		}
	}
}

func TestReportLocalDaysRejected(t *testing.T) {
	s, _ := zoneServer(t)
	const days = "from_day=2026-03-01&to_day=2026-03-02"
	const combined = "from_day and to_day cannot be combined with range, from or to"
	for query, want := range map[string]string{
		days + "&range=today":                    combined,
		days + "&from=2026-03-01":                combined,
		days + "&to=2026-03-01":                  combined,
		"from_day=2026-03-01":                    "to_day is required",
		"to_day=2026-03-01":                      "from_day is required",
		"from_day=2026-03-01T00:00:00Z&to_day=x": "from_day must be YYYY-MM-DD",
		"from_day=2026-03-01&to_day=x":           "to_day must be YYYY-MM-DD",
		"from_day=2026-03-02&to_day=2026-03-01":  "to_day must not be before from_day",
		"from_day=2025-01-01&to_day=2026-01-02":  "range must be at most 366 days",
		days + "&timezone=Nope/No":               "timezone must be a valid IANA time zone",
	} {
		for _, target := range []string{
			"/api/reports/export?format=csv&kind=instance&" + query,
			"/api/reports/export?format=csv&kind=risk&preset=xp_cmdshell_use&" + query,
		} {
			w := exportRequest(t, s, target)
			var out map[string]string
			_ = json.Unmarshal(w.Body.Bytes(), &out)
			if w.Code != http.StatusBadRequest || out["error"] != want {
				t.Errorf("%s = %d %s, want 400 %q", target, w.Code, w.Body, want)
			}
		}
	}
}

func exportRequestTo(h http.HandlerFunc, target string) *httptest.ResponseRecorder {
	w := httptest.NewRecorder()
	h(w, httptest.NewRequest(http.MethodGet, target, nil))
	return w
}

func TestReportRiskReasonInSpanish(t *testing.T) {
	s, st := zoneServer(t)
	zoneEvent(t, st, "x", "i1", time.Date(2026, 3, 9, 14, 0, 0, 0, time.UTC))
	rep := zoneGet(t, s, s.handleReportRisk, "/api/reports/risk?preset=xp_cmdshell_use&range=today")
	if got := pick(t, rep, "rows", 0, "reason"); got != "xp_cmdshell action" {
		t.Errorf("reason = %v, want it unchanged", got)
	}
	if got := pick(t, rep, "rows", 0, "reason_es"); got != "Acción xp_cmdshell" {
		t.Errorf("reason_es = %v", got)
	}
}
