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
	Previous *struct {
		Events            int64 `json:"events"`
		Failed            int64 `json:"failed"`
		FailedLogins      int64 `json:"failed_logins"`
		DDL               int64 `json:"ddl"`
		PermissionChanges int64 `json:"permission_changes"`
	} `json:"previous"`
	ByDatabase []struct {
		InstanceID   string `json:"instance_id"`
		DatabaseName string `json:"database_name"`
		Count        int64  `json:"count"`
	} `json:"by_database"`
	TopObjects []struct {
		ObjectName string `json:"object_name"`
		Count      int64  `json:"count"`
	} `json:"top_objects"`
	TopApplications []struct {
		ApplicationName string `json:"application_name"`
		Count           int64  `json:"count"`
	} `json:"top_applications"`
	RecentIncidents []struct {
		ID          string `json:"id"`
		RuleID      string `json:"rule_id"`
		RuleName    string `json:"rule_name"`
		Status      string `json:"status"`
		GroupKey    string `json:"group_key"`
		EventCount  int    `json:"event_count"`
		OpenedAt    string `json:"opened_at"`
		LastEventAt string `json:"last_event_at"`
	} `json:"recent_incidents"`
	AgentsByVersion []struct {
		Version string `json:"version"`
		Count   int64  `json:"count"`
	} `json:"agents_by_version"`
	CertsExpiring30d          int64 `json:"certs_expiring_30d"`
	InstancesWithoutInventory []struct {
		InstanceID string `json:"instance_id"`
		Name       string `json:"name"`
	} `json:"instances_without_inventory"`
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
	if got := decode[map[string]string](t, w)["error"]; got != "range must be 1h, 24h, 7d, 30d or all" {
		t.Errorf("error = %q", got)
	}
	if w := alarmReq(h, "POST", "/api/dashboard", ""); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("POST = %d, want 405", w.Code)
	}
}

func TestDashboardAllRange(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	old := now.Add(-9 * 24 * time.Hour)
	ev := func(id, cat string, ok bool, at time.Time, seq uint64) store.Event {
		host := "203.0.113.7"
		return store.Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
			Category: cat, Action: "A", Principal: "sa", ClientHost: &host, Success: ok, Severity: "info",
			SessionID: "s", SequenceNo: seq, Raw: "{}"}
	}
	for _, e := range []store.Event{
		ev("all1", "login", false, old, 1),
		ev("all2", "ddl", true, now.Add(-time.Minute), 2),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	w := alarmReq(h, "GET", "/api/dashboard?range=all&instance=i1", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := decode[dashBody](t, w)
	from, err := time.Parse(time.RFC3339, body.Range.From)
	if err != nil {
		t.Fatalf("range.from: %v", err)
	}
	to, err := time.Parse(time.RFC3339, body.Range.To)
	if err != nil {
		t.Fatalf("range.to: %v", err)
	}
	// Days are local days of the default platform zone, UTC-6 all year.
	wantFrom := old.Add(-6 * time.Hour).Truncate(24 * time.Hour).Add(6 * time.Hour)
	if !from.Equal(wantFrom) || to.Hour() != 6 || to.Minute() != 0 || to.Second() != 0 || to.Nanosecond() != 0 {
		t.Errorf("range = %v..%v, want from %v and local midnight to", from, to, wantFrom)
	}
	if body.Range.BucketSeconds != 86400 {
		t.Errorf("bucket_seconds = %d, want 86400", body.Range.BucketSeconds)
	}
	wantSeries := int(to.Sub(from) / (24 * time.Hour))
	if len(body.Series) != wantSeries || wantSeries < 10 {
		t.Errorf("series len = %d, want %d (>=10)", len(body.Series), wantSeries)
	}
	if body.Series[0]["t"] != body.Range.From || body.Series[0]["login"] != float64(1) || body.Series[0]["failed"] != float64(1) {
		t.Errorf("series[0] = %v", body.Series[0])
	}
	ddlIdx := int(now.Add(-time.Minute).Sub(from) / (24 * time.Hour))
	if ddlIdx < 0 || ddlIdx >= len(body.Series) {
		t.Fatalf("ddl bucket index %d out of range 0..%d", ddlIdx, len(body.Series))
	}
	if body.Series[ddlIdx]["ddl"] != float64(1) {
		t.Errorf("series[%d] = %v, want ddl 1", ddlIdx, body.Series[ddlIdx])
	}
	if body.Totals["events"] != 2 || body.Totals["failed"] != 1 || body.Totals["ddl"] != 1 ||
		body.ByCategory["login"] != 1 || body.ByCategory["ddl"] != 1 {
		t.Errorf("totals=%v by_category=%v", body.Totals, body.ByCategory)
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

func TestDashboard1hRange(t *testing.T) {
	h, _ := newTestHandler(t)
	w := alarmReq(h, "GET", "/api/dashboard?range=1h", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := decode[dashBody](t, w)
	if body.Range.BucketSeconds != 300 || len(body.Series) != 12 {
		t.Errorf("bucket = %d series = %d, want 300 and 12", body.Range.BucketSeconds, len(body.Series))
	}
	from, err := time.Parse(time.RFC3339, body.Range.From)
	if err != nil {
		t.Fatalf("range.from: %v", err)
	}
	to, err := time.Parse(time.RFC3339, body.Range.To)
	if err != nil {
		t.Fatalf("range.to: %v", err)
	}
	if to.Sub(from) != time.Hour {
		t.Errorf("range = %v..%v, want one hour", from, to)
	}
	if body.Previous == nil {
		t.Error("previous = null for 1h, want the preceding window")
	}
}

func TestDashboardInsightsEmptyStoreKeepsArraysNonNull(t *testing.T) {
	h, _ := newTestHandler(t)
	for _, target := range []string{"/api/dashboard", "/api/dashboard?range=all"} {
		w := alarmReq(h, "GET", target, "")
		if w.Code != http.StatusOK {
			t.Fatalf("%s = %d body=%s", target, w.Code, w.Body)
		}
		body := decode[dashBody](t, w)
		if body.ByDatabase == nil || body.TopObjects == nil || body.TopApplications == nil ||
			body.RecentIncidents == nil || body.AgentsByVersion == nil || body.InstancesWithoutInventory == nil {
			t.Errorf("%s has a null insight array", target)
		}
		if body.CertsExpiring30d != 0 {
			t.Errorf("%s certs_expiring_30d = %d, want 0", target, body.CertsExpiring30d)
		}
		if target == "/api/dashboard?range=all" {
			if body.Previous != nil {
				t.Errorf("previous for all = %+v, want null", *body.Previous)
			}
		} else if body.Previous == nil || *body.Previous != (struct {
			Events            int64 `json:"events"`
			Failed            int64 `json:"failed"`
			FailedLogins      int64 `json:"failed_logins"`
			DDL               int64 `json:"ddl"`
			PermissionChanges int64 `json:"permission_changes"`
		}{}) {
			t.Errorf("previous = %+v, want a zero window", body.Previous)
		}
	}
}

func TestDashboardInsightsAndDatabaseScope(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	host := "10.0.0.1"
	ev := func(id, instance, database, object, app, category string, ok bool, at time.Time, seq uint64) store.Event {
		e := store.Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance, Engine: "sql_server",
			Category: category, Action: "A", Principal: "sa", ClientHost: &host, Success: ok, Severity: "info",
			SessionID: "s", SequenceNo: seq, Raw: "{}"}
		if database != "" {
			e.DatabaseName = strPtr(database)
		}
		if object != "" {
			e.ObjectName = strPtr(object)
		}
		if app != "" {
			e.ApplicationName = strPtr(app)
		}
		return e
	}
	for _, e := range []store.Event{
		ev("d1", "i1", "db1", "dbo.a", "SSMS", "dml", true, now.Add(-time.Minute), 1),
		ev("d2", "i1", "db1", "dbo.a", "SSMS", "dml", true, now.Add(-2*time.Minute), 2),
		ev("d3", "i1", "db2", "dbo.b", "sqlcmd", "ddl", true, now.Add(-3*time.Minute), 3),
		ev("d4", "i2", "db1", "dbo.c", "SSMS", "login", false, now.Add(-4*time.Minute), 4),
		ev("d5", "i1", "db1", "dbo.d", "SSMS", "permission", true, now.Add(-25*time.Hour), 5),
	} {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}

	w := alarmReq(h, "GET", "/api/dashboard?range=24h&instance=i1&database=db1", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := decode[dashBody](t, w)
	if body.Totals["events"] != 2 {
		t.Errorf("totals = %v, want 2 scoped events", body.Totals)
	}
	if len(body.ByDatabase) != 1 || body.ByDatabase[0].InstanceID != "i1" ||
		body.ByDatabase[0].DatabaseName != "db1" || body.ByDatabase[0].Count != 2 {
		t.Errorf("by_database = %+v", body.ByDatabase)
	}
	if len(body.TopObjects) != 1 || body.TopObjects[0].ObjectName != "dbo.a" || body.TopObjects[0].Count != 2 {
		t.Errorf("top_objects = %+v", body.TopObjects)
	}
	if len(body.TopApplications) != 1 || body.TopApplications[0].ApplicationName != "SSMS" || body.TopApplications[0].Count != 2 {
		t.Errorf("top_applications = %+v", body.TopApplications)
	}
	if body.Previous == nil || body.Previous.Events != 1 || body.Previous.PermissionChanges != 1 {
		t.Errorf("previous = %+v, want the one permission event of the preceding window", body.Previous)
	}

	// Dropping the database scope widens the event aggregates to the instance.
	w = alarmReq(h, "GET", "/api/dashboard?range=24h&instance=i1", "")
	body = decode[dashBody](t, w)
	if body.Totals["events"] != 3 || len(body.ByDatabase) != 2 || body.ByDatabase[1].DatabaseName != "db2" {
		t.Errorf("instance-scoped totals = %v by_database = %+v", body.Totals, body.ByDatabase)
	}
}

func TestDashboardFleetHealth(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	for _, a := range []struct{ id, instance, version string }{
		{"a1", "i1", "1.0"}, {"a2", "i2", "2.0"}, {"a3", "i3", "2.0"},
	} {
		if err := st.UpsertAgent(ctx, a.id, a.instance, a.version, now); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.ReplaceInventory(ctx, "i1", "db", []store.InventoryTable{{SchemaName: "dbo", TableName: "t"}}, now); err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		serial   string
		notAfter time.Time
	}{
		{"soon", now.Add(10 * 24 * time.Hour)},
		{"later", now.Add(40 * 24 * time.Hour)},
	} {
		if err := st.RecordCertificate(ctx, store.IssuedCert{Serial: c.serial, Kind: store.CertKindClient,
			Identity: "i1", NotBefore: now, NotAfter: c.notAfter, IssuedAt: now}); err != nil {
			t.Fatal(err)
		}
	}

	w := alarmReq(h, "GET", "/api/dashboard", "")
	if w.Code != http.StatusOK {
		t.Fatalf("status = %d body=%s", w.Code, w.Body)
	}
	body := decode[dashBody](t, w)
	if len(body.AgentsByVersion) != 2 || body.AgentsByVersion[0].Version != "2.0" ||
		body.AgentsByVersion[0].Count != 2 || body.AgentsByVersion[1].Version != "1.0" {
		t.Errorf("agents_by_version = %+v", body.AgentsByVersion)
	}
	if body.CertsExpiring30d != 1 {
		t.Errorf("certs_expiring_30d = %d, want 1", body.CertsExpiring30d)
	}
	if len(body.InstancesWithoutInventory) != 2 || body.InstancesWithoutInventory[0].InstanceID != "i2" ||
		body.InstancesWithoutInventory[1].InstanceID != "i3" {
		t.Errorf("instances_without_inventory = %+v", body.InstancesWithoutInventory)
	}
}

func TestDashboardRecentIncidentsJSON(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "rule-a", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 60, NotifyChannel: "log", Enabled: true}, now)
	if err != nil {
		t.Fatal(err)
	}
	ackInc, err := st.OpenIncident(ctx, rule.ID, "k1", 3, now.Add(-2*time.Minute), now.Add(-time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	openInc, err := st.OpenIncident(ctx, rule.ID, "k2", 1, now.Add(-3*time.Minute), now)
	if err != nil {
		t.Fatal(err)
	}
	resolvedInc, err := st.OpenIncident(ctx, rule.ID, "k3", 1, now.Add(-4*time.Minute), now.Add(-4*time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if err := st.AckIncident(ctx, ackInc.ID); err != nil {
		t.Fatal(err)
	}
	if err := st.ResolveIncident(ctx, resolvedInc.ID, now); err != nil {
		t.Fatal(err)
	}

	w := alarmReq(h, "GET", "/api/dashboard", "")
	body := decode[dashBody](t, w)
	if len(body.RecentIncidents) != 2 {
		t.Fatalf("recent_incidents = %+v, want 2", body.RecentIncidents)
	}
	first := body.RecentIncidents[0]
	if first.ID != openInc.ID || first.RuleID != rule.ID || first.RuleName != "rule-a" ||
		first.Status != "open" || first.GroupKey != "k2" || first.EventCount != 1 ||
		first.OpenedAt == "" || first.LastEventAt == "" {
		t.Errorf("recent_incidents[0] = %+v", first)
	}
	second := body.RecentIncidents[1]
	if second.ID != ackInc.ID || second.Status != "ack" || second.EventCount != 3 {
		t.Errorf("recent_incidents[1] = %+v", second)
	}
	for _, inc := range body.RecentIncidents {
		if inc.ID == resolvedInc.ID {
			t.Error("resolved incident appears in recent_incidents")
		}
	}
}
