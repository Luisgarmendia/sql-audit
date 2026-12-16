package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

type dashBody struct {
	Range struct {
		From          string `json:"from"`
		To            string `json:"to"`
		BucketSeconds int    `json:"bucket_seconds"`
	} `json:"range"`
	Totals     map[string]int64 `json:"totals"`
	ByCategory map[string]int64 `json:"by_category"`
	Series     []map[string]any `json:"series"`
	Principals []struct {
		Principal string `json:"principal"`
		Count     int64  `json:"count"`
		LastAt    string `json:"last_at"`
	} `json:"top_failed_principals"`
	Hosts   []map[string]any `json:"top_failed_hosts"`
	Changes []map[string]any `json:"recent_changes"`
	Fleet   struct {
		Instances    int              `json:"instances"`
		AgentsOnline int              `json:"agents_online"`
		Items        []map[string]any `json:"items"`
	} `json:"fleet"`
	Incidents struct {
		Open   int              `json:"open"`
		Ack    int              `json:"ack"`
		Latest []map[string]any `json:"latest"`
	} `json:"incidents"`
}

func TestDashboardEmptyStoreKeepsArraysNonNull(t *testing.T) {
	h, _ := newTestHandler(t)
	w := alarmReq(h, "GET", "/api/dashboard", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(w.Body.Bytes(), &raw); err != nil {
		t.Fatalf("decode %s: %v", w.Body, err)
	}
	if len(raw["series"]) == 0 || raw["series"][0] != '[' {
		t.Errorf("series = %s, want array", raw["series"])
	}
	for _, key := range []string{"top_failed_principals", "top_failed_hosts", "recent_changes"} {
		if string(raw[key]) != "[]" {
			t.Errorf("%s = %s, want []", key, raw[key])
		}
	}
	var fleet map[string]json.RawMessage
	if err := json.Unmarshal(raw["fleet"], &fleet); err != nil {
		t.Fatalf("decode fleet %s: %v", raw["fleet"], err)
	}
	if string(fleet["items"]) != "[]" {
		t.Errorf("fleet.items = %s, want []", fleet["items"])
	}
	var incidents map[string]json.RawMessage
	if err := json.Unmarshal(raw["incidents"], &incidents); err != nil {
		t.Fatalf("decode incidents %s: %v", raw["incidents"], err)
	}
	if string(incidents["latest"]) != "[]" {
		t.Errorf("incidents.latest = %s, want []", incidents["latest"])
	}
}

func TestEventsEmptyStoreKeepsItemsArray(t *testing.T) {
	h, _ := newTestHandler(t)
	w := alarmReq(h, "GET", "/api/events", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(w.Body.Bytes(), &raw); err != nil {
		t.Fatalf("decode %s: %v", w.Body, err)
	}
	if string(raw["items"]) != "[]" {
		t.Errorf("items = %s, want []", raw["items"])
	}
}

func TestDashboardRequiresToken(t *testing.T) {
	st := mustStore(t)
	h := api.NewHandler(st, nil, testAdminToken)
	r := httptest.NewRequest(http.MethodGet, "/api/dashboard", nil)
	r.Host = "127.0.0.1:8080"
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusUnauthorized {
		t.Fatalf("status = %d, want 401", w.Code)
	}
}

func TestDashboardBadRangeAndMethod(t *testing.T) {
	h, _ := newTestHandler(t)
	w := alarmReq(h, "GET", "/api/dashboard?range=1y", "")
	if w.Code != http.StatusBadRequest || w.Header().Get("Content-Type") != "application/json" {
		t.Fatalf("bad range = %d %q", w.Code, w.Header().Get("Content-Type"))
	}
	if got := decode[map[string]string](t, w)["error"]; got != "range must be 24h, 7d or 30d" {
		t.Errorf("error = %q", got)
	}
	if w := alarmReq(h, "POST", "/api/dashboard", ""); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("POST = %d, want 405", w.Code)
	}
}

func TestDashboardShape(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	ev := func(id, cat string, ok bool, at time.Time, seq uint64) store.Event {
		host := "203.0.113.7"
		return store.Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: cat, Action: "A", Principal: "sa", ClientHost: &host, Success: ok, Severity: "info",
			SessionID: "s", SequenceNo: seq, Raw: "{}"}
	}
	for _, e := range []store.Event{
		ev("d1", "login", false, now.Add(-time.Minute), 1),
		ev("d2", "ddl", true, now.Add(-2*time.Minute), 2),
		ev("d3", "dml", true, now.Add(-3*time.Minute), 3),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.UpsertAgent(ctx, "ag", "i1", "1", now); err != nil {
		t.Fatal(err)
	}
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "rule-a", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.OpenIncident(ctx, rule.ID, "{}", 1, now, now); err != nil {
		t.Fatal(err)
	}

	for rng, n := range map[string]int{"": 24, "24h": 24, "7d": 28, "30d": 30} {
		target := "/api/dashboard"
		if rng != "" {
			target += "?range=" + rng
		}
		w := alarmReq(h, "GET", target, "")
		if w.Code != http.StatusOK {
			t.Fatalf("%s = %d %s", target, w.Code, w.Body)
		}
		body := decode[dashBody](t, w)
		if len(body.Series) != n {
			t.Errorf("%s series = %d, want %d", target, len(body.Series), n)
		}
		if _, err := time.Parse(time.RFC3339, body.Range.From); err != nil {
			t.Errorf("range.from: %v", err)
		}
		if _, err := time.Parse(time.RFC3339, body.Range.To); err != nil {
			t.Errorf("range.to: %v", err)
		}
		if body.Totals["events"] != 3 || body.Totals["failed"] != 1 || body.Totals["failed_logins"] != 1 ||
			body.Totals["ddl"] != 1 || body.Totals["permission"] != 0 {
			t.Errorf("%s totals = %v", target, body.Totals)
		}
		if len(body.ByCategory) != 5 || body.ByCategory["login"] != 1 || body.ByCategory["dml"] != 1 {
			t.Errorf("by_category = %v", body.ByCategory)
		}
		if len(body.Principals) != 1 || body.Principals[0].Principal != "sa" || body.Principals[0].Count != 1 {
			t.Errorf("principals = %+v", body.Principals)
		}
		if len(body.Hosts) != 1 || body.Hosts[0]["client_host"] != "203.0.113.7" {
			t.Errorf("hosts = %v", body.Hosts)
		}
		if len(body.Changes) != 1 || body.Changes[0]["id"] != "d2" || body.Changes[0]["category"] != "ddl" {
			t.Errorf("changes = %v", body.Changes)
		}
		if body.Fleet.Instances != 1 || body.Fleet.AgentsOnline != 1 || len(body.Fleet.Items) != 1 ||
			body.Fleet.Items[0]["agent_online"] != true || body.Fleet.Items[0]["events_in_range"] != float64(3) {
			t.Errorf("fleet = %+v", body.Fleet)
		}
		if body.Incidents.Open != 1 || len(body.Incidents.Latest) != 1 || body.Incidents.Latest[0]["rule_name"] != "rule-a" {
			t.Errorf("incidents = %+v", body.Incidents)
		}
	}
	// instance scoping: an unknown instance has no events but fleet still lists i1.
	w := alarmReq(h, "GET", "/api/dashboard?instance=nope", "")
	got := decode[struct {
		Totals map[string]int64 `json:"totals"`
		Fleet  struct {
			Items []map[string]any `json:"items"`
		} `json:"fleet"`
		Recent []any `json:"recent_changes"`
	}](t, w)
	if got.Totals["events"] != 0 || len(got.Fleet.Items) != 1 || got.Recent == nil || len(got.Recent) != 0 {
		t.Errorf("scoped = %+v", got)
	}
}
