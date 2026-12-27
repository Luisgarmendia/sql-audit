package api_test

import (
	"archive/zip"
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

func newEvidenceEnv(t *testing.T, now time.Time) (http.Handler, *store.Store, string) {
	t.Helper()
	dataDir := t.TempDir()
	h, st := newStorageEnv(t, dataDir,
		api.WithSMTPSettings(nil, archiveMasterKey),
		api.WithClock(func() time.Time { return now }))
	return h, st, dataDir
}

func evidenceRequest(t *testing.T, h http.Handler, target, token string) *httptest.ResponseRecorder {
	t.Helper()
	r := httptest.NewRequest(http.MethodGet, target, nil)
	r.Host = "127.0.0.1:8080"
	r.Header.Set("Authorization", "Bearer "+token)
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

type evidencePackage struct {
	entries  map[string][]byte
	manifest archive.EvidenceManifest
}

func readEvidenceZip(t *testing.T, body []byte) evidencePackage {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(body), int64(len(body)))
	if err != nil {
		t.Fatalf("open evidence zip: %v", err)
	}
	entries := map[string][]byte{}
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatal(err)
		}
		b, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatal(err)
		}
		entries[f.Name] = b
	}
	var m archive.EvidenceManifest
	if err := json.Unmarshal(entries["manifest.json"], &m); err != nil {
		t.Fatalf("manifest: %v", err)
	}
	return evidencePackage{entries: entries, manifest: m}
}

func evidenceEvents(t *testing.T, data []byte) []map[string]any {
	t.Helper()
	text := strings.TrimSuffix(string(data), "\n")
	if text == "" {
		return nil
	}
	var out []map[string]any
	for _, line := range strings.Split(text, "\n") {
		var row map[string]any
		if err := json.Unmarshal([]byte(line), &row); err != nil {
			t.Fatalf("event line %q: %v", line, err)
		}
		out = append(out, row)
	}
	return out
}

func seedEvidenceEvents(t *testing.T, st *store.Store) {
	t.Helper()
	ctx := context.Background()
	t0 := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	events := []store.Event{
		{ID: "e2", OccurredAt: t0.Add(time.Minute), ReceivedAt: t0.Add(2 * time.Minute),
			InstanceID: "i1", DatabaseName: strPtr("db1"), Engine: "sql_server", Category: "ddl", Action: "CREATE_TABLE",
			Principal: "bob", ClientHost: strPtr("10.0.0.2"), ObjectName: strPtr("dbo.t"), Success: true, Severity: "info",
			SessionID: "s2", SequenceNo: 2, Raw: `{"n":2}`},
		{ID: "e1", OccurredAt: t0, ReceivedAt: t0.Add(time.Second),
			InstanceID: "i1", DatabaseName: strPtr("db1"), Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED",
			Principal: "alice", ClientHost: strPtr("10.0.0.1"), Success: false, Severity: "high",
			SessionID: "s1", SequenceNo: 1, Raw: `{"n":1}`},
		{ID: "batch", OccurredAt: t0.Add(30 * time.Second), ReceivedAt: t0.Add(40 * time.Second),
			InstanceID: "i1", DatabaseName: strPtr("db1"), Engine: "sql_server", Category: "dml", Action: "BATCH_COMPLETED",
			Principal: "alice", Success: true, Severity: "info", SessionID: "s3", SequenceNo: 3, Raw: `{"n":3}`},
		{ID: "e4", OccurredAt: t0.Add(2 * time.Minute), ReceivedAt: t0.Add(3 * time.Minute),
			InstanceID: "i2", DatabaseName: strPtr("db2"), Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED",
			Principal: "carol", ClientHost: strPtr("10.0.0.3"), Success: false, Severity: "high",
			SessionID: "s4", SequenceNo: 1, Raw: `{"n":4}`},
	}
	for _, e := range events {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
}

func TestEvidenceRangeEndpointPackageAndFilters(t *testing.T) {
	now := time.Date(2026, 2, 2, 12, 0, 0, 0, time.UTC)
	h, st, dataDir := newEvidenceEnv(t, now)
	seedEvidenceEvents(t, st)
	viewer := viewerToken(t, st)
	target := "/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z&instance_id=i1"
	w := evidenceRequest(t, h, target, viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("evidence = %d %s", w.Code, w.Body)
	}
	if ct := w.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/zip") {
		t.Fatalf("Content-Type = %q", ct)
	}
	if cd := w.Header().Get("Content-Disposition"); !strings.Contains(cd, "attachment") || !strings.Contains(cd, ".zip") {
		t.Fatalf("Content-Disposition = %q", cd)
	}
	pkg := readEvidenceZip(t, w.Body.Bytes())
	if _, ok := pkg.entries["incident.json"]; ok {
		t.Fatal("range package has incident.json")
	}
	m := pkg.manifest
	if m.Format != "sqlaudit-evidence-v1" || m.Kind != "range" || m.EventCount != 2 ||
		m.FirstEventID != "e1" || m.LastEventID != "e2" || m.KeyID == "" ||
		m.Filters["instance_id"] != "i1" || m.Filters["from"] == "" || m.Filters["to"] == "" {
		t.Fatalf("manifest = %+v", m)
	}
	events := evidenceEvents(t, pkg.entries["events.jsonl"])
	gotIDs := []string{events[0]["id"].(string), events[1]["id"].(string)}
	if strings.Join(gotIDs, ",") != "e1,e2" {
		t.Fatalf("events order = %v", gotIDs)
	}
	if raw, ok := events[0]["raw"].(map[string]any); !ok || raw["n"] != float64(1) {
		t.Fatalf("raw not parsed object: %#v", events[0]["raw"])
	}
	for _, col := range []string{"id", "occurred_at", "received_at", "instance_id", "database_name", "engine", "category",
		"action", "principal", "client_host", "object_name", "success", "severity", "session_id", "sequence_no", "raw",
		"application_name", "statement"} {
		if _, ok := events[0][col]; !ok {
			t.Errorf("event lacks column %q: %v", col, events[0])
		}
	}
	sum := sha256.Sum256(pkg.entries["events.jsonl"])
	if m.EventsSHA256 != hex.EncodeToString(sum[:]) {
		t.Fatalf("sha mismatch %s", m.EventsSHA256)
	}
	key, err := archive.EnsureKey(dataDir, archiveMasterKey)
	if err != nil {
		t.Fatal(err)
	}
	pub := key.Public()
	if !ed25519.Verify(pub, pkg.entries["manifest.json"], pkg.entries["manifest.sig"]) {
		t.Fatal("signature does not verify")
	}
	if _, err := archive.VerifyEvidenceBytes(w.Body.Bytes(), pub); err != nil {
		t.Fatalf("verify package: %v", err)
	}
	// include_batches=1 reveals the hidden batch row.
	w = evidenceRequest(t, h, target+"&include_batches=1", viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("include_batches = %d %s", w.Code, w.Body)
	}
	pkg = readEvidenceZip(t, w.Body.Bytes())
	if pkg.manifest.EventCount != 3 || pkg.manifest.Filters["include_batches"] != "1" {
		t.Fatalf("include_batches manifest = %+v", pkg.manifest)
	}
	// Other range filters are applied.
	w = evidenceRequest(t, h, "/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z&principal=bob&category=ddl&action=CREATE_TABLE&object=dbo.t&database=db1&client_host=10.0.0.2", viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("filtered = %d %s", w.Code, w.Body)
	}
	pkg = readEvidenceZip(t, w.Body.Bytes())
	if pkg.manifest.EventCount != 1 || pkg.manifest.FirstEventID != "e2" {
		t.Fatalf("filtered manifest = %+v", pkg.manifest)
	}
}

func TestEvidenceIncidentEndpointRelatedEventsAndChanges(t *testing.T) {
	now := time.Date(2026, 3, 1, 10, 30, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{
		Name: "failed logins", Filter: store.AlarmFilter{Category: "login"},
		GroupBy: []string{"principal", "instance_id"}, Threshold: 2, WindowSeconds: 600,
		NotifyChannel: "log", Enabled: true,
	}, now.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	at := now.Add(-5 * time.Minute)
	seed := []store.Event{
		{ID: "e1", OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", Success: false, Severity: "high", SessionID: "s", SequenceNo: 1, Raw: `{"n":1}`},
		{ID: "e2", OccurredAt: at.Add(time.Minute), ReceivedAt: at.Add(time.Minute), InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", Success: false, Severity: "high", SessionID: "s", SequenceNo: 2, Raw: `{"n":2}`},
		{ID: "batch", OccurredAt: at.Add(30 * time.Second), ReceivedAt: at.Add(30 * time.Second), InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "BATCH_COMPLETED", Principal: "alice", Success: false, Severity: "high", SessionID: "s", SequenceNo: 3, Raw: `{"n":3}`},
		{ID: "other", OccurredAt: at.Add(time.Minute), ReceivedAt: at.Add(time.Minute), InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "bob", Success: false, Severity: "high", SessionID: "s", SequenceNo: 4, Raw: `{"n":4}`},
	}
	for _, e := range seed {
		if err := st.Insert(ctx, e); err != nil {
			t.Fatal(err)
		}
	}
	inc, err := st.OpenIncident(ctx, rule.ID, `{"principal":"alice","instance_id":"i1"}`, 2, now.Add(-10*time.Minute), at)
	if err != nil {
		t.Fatal(err)
	}
	viewer := viewerToken(t, st)
	w := evidenceRequest(t, h, "/api/evidence?incident_id="+inc.ID, viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("incident evidence = %d %s", w.Code, w.Body)
	}
	pkg := readEvidenceZip(t, w.Body.Bytes())
	if pkg.manifest.Kind != "incident" || pkg.manifest.IncidentID != inc.ID || pkg.manifest.EventCount != 2 ||
		pkg.manifest.FirstEventID != "e1" || pkg.manifest.LastEventID != "e2" {
		t.Fatalf("manifest = %+v", pkg.manifest)
	}
	var doc struct {
		ID       string            `json:"id"`
		EventIDs []string          `json:"event_ids"`
		Changes  []json.RawMessage `json:"changes"`
	}
	if err := json.Unmarshal(pkg.entries["incident.json"], &doc); err != nil {
		t.Fatalf("incident.json: %v", err)
	}
	if doc.ID != inc.ID || strings.Join(doc.EventIDs, ",") != "e1,e2" || doc.Changes == nil {
		t.Fatalf("incident.json = %+v", doc)
	}
	var genericDoc map[string]any
	if err := json.Unmarshal(pkg.entries["incident.json"], &genericDoc); err != nil {
		t.Fatal(err)
	}
	var detail struct {
		DistinctStatements int `json:"distinct_statements"`
	}
	detailResp := alarmReq(h, "GET", "/api/incidents/"+inc.ID, "")
	if detailResp.Code != http.StatusOK {
		t.Fatalf("detail = %d %s", detailResp.Code, detailResp.Body)
	}
	if err := json.Unmarshal(detailResp.Body.Bytes(), &detail); err != nil {
		t.Fatal(err)
	}
	if got, _ := genericDoc["distinct_statements"].(float64); int(got) != detail.DistinctStatements {
		t.Fatalf("incident.json distinct_statements = %v, detail = %d", genericDoc["distinct_statements"], detail.DistinctStatements)
	}

	// Baseline incident includes its changes.
	baselineRule, err := st.CreateRule(ctx, store.AlarmRule{
		Name: "baseline changes", TemplateID: "baseline", Filter: store.AlarmFilter{},
		GroupBy: []string{"instance_id"}, Threshold: 1, WindowSeconds: 3600,
		NotifyChannel: "log", Enabled: true,
	}, now.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	items := func(v string) []store.BaselineItem {
		return []store.BaselineItem{{Section: "server_config", Key: "xp_cmdshell", Value: v}}
	}
	if _, err := st.ReplaceBaseline(ctx, "i1", items(`{"value":0}`), now.Add(-time.Hour)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.ReplaceBaseline(ctx, "i1", items(`{"value":1}`), now.Add(-time.Minute)); err != nil {
		t.Fatal(err)
	}
	binc, err := st.OpenIncident(ctx, baselineRule.ID, `{"instance_id":"i1"}`, 1, now.Add(-30*time.Second), now.Add(-time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if err := st.CoverBaselineIncident(ctx, baselineRule, binc.ID, binc.GroupKey, now.Add(-time.Hour), now); err != nil {
		t.Fatal(err)
	}
	w = evidenceRequest(t, h, "/api/evidence?incident_id="+binc.ID, viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("baseline evidence = %d %s", w.Code, w.Body)
	}
	pkg = readEvidenceZip(t, w.Body.Bytes())
	var bdoc struct {
		EventIDs []string          `json:"event_ids"`
		Changes  []json.RawMessage `json:"changes"`
	}
	if err := json.Unmarshal(pkg.entries["incident.json"], &bdoc); err != nil {
		t.Fatal(err)
	}
	if len(bdoc.Changes) != 1 || len(bdoc.EventIDs) != pkg.manifest.EventCount {
		t.Fatalf("baseline incident doc = %s (manifest %+v)", pkg.entries["incident.json"], pkg.manifest)
	}
	if pkg.manifest.EventCount != 3 {
		t.Fatalf("baseline event count = %d, want 3 visible events", pkg.manifest.EventCount)
	}

	if w := evidenceRequest(t, h, "/api/evidence?incident_id=nope", viewer); w.Code != http.StatusNotFound {
		t.Fatalf("unknown incident = %d %s", w.Code, w.Body)
	}
}

func TestEvidenceRejectsOversizedRange(t *testing.T) {
	now := time.Date(2026, 2, 2, 12, 0, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	seedEvidenceEvents(t, st)
	viewer := viewerToken(t, st)
	for _, target := range []string{
		"/api/evidence?from=2026-01-01T00:00:00Z&to=2027-01-03T00:00:00Z",
		"/api/evidence?from=2026-01-01T00:00:00Z&to=2027-01-02T00:00:01Z",
	} {
		w := evidenceRequest(t, h, target, viewer)
		if w.Code != http.StatusUnprocessableEntity {
			t.Fatalf("%s = %d %s, want 422", target, w.Code, w.Body)
		}
		if strings.TrimSpace(w.Body.String()) != `{"error":"range must be at most 366 days"}` {
			t.Fatalf("%s body = %s", target, w.Body)
		}
		if strings.HasPrefix(w.Header().Get("Content-Type"), "application/zip") {
			t.Fatalf("%s returned a zip for an oversized range", target)
		}
	}
	// The maximum inclusive range is still accepted.
	if w := evidenceRequest(t, h, "/api/evidence?from=2026-01-01T00:00:00Z&to=2027-01-02T00:00:00Z", viewer); w.Code != http.StatusOK {
		t.Fatalf("exact maximum range = %d %s, want 200", w.Code, w.Body)
	}
}

func TestEvidenceRejectsTooManyRows(t *testing.T) {
	now := time.Date(2026, 2, 2, 12, 0, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	ctx := context.Background()
	at := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	const evidenceRowCap = 10000
	total := evidenceRowCap + 1
	events := make([]store.Event, 0, total)
	for i := 0; i < total; i++ {
		events = append(events, store.Event{
			ID: fmt.Sprintf("cap-%05d", i), OccurredAt: at.Add(time.Duration(i) * time.Millisecond),
			ReceivedAt: at, InstanceID: "i1", Engine: "sql_server", Category: "login",
			Action: "LOGIN_FAILED", Principal: "alice", Success: false, Severity: "info",
			SessionID: "s", SequenceNo: uint64(i + 1), Raw: `{}`,
		})
	}
	accepted, duplicates, rejected, err := st.InsertBatch(ctx, events)
	if err != nil || accepted != total || duplicates != 0 || rejected != 0 {
		t.Fatalf("seed = %d/%d/%d err=%v, want %d/0/0", accepted, duplicates, rejected, err, total)
	}
	viewer := viewerToken(t, st)
	target := "/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z&instance_id=i1"
	w := evidenceRequest(t, h, target, viewer)
	if w.Code != http.StatusRequestEntityTooLarge {
		t.Fatalf("range over row cap = %d %s, want 413", w.Code, w.Body)
	}
	if strings.TrimSpace(w.Body.String()) != fmt.Sprintf(`{"error":"evidence exceeds maximum row count of %d"}`, evidenceRowCap) {
		t.Fatalf("row cap body = %s", w.Body)
	}

	rule, err := st.CreateRule(ctx, store.AlarmRule{
		Name: "cap rule", Filter: store.AlarmFilter{Category: "login"}, GroupBy: []string{"principal"},
		Threshold: total, WindowSeconds: 3600, NotifyChannel: "log", Enabled: true,
	}, now.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	key, err := store.GroupKey(rule.GroupBy, []string{"alice"})
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, key, total, at, at)
	if err != nil {
		t.Fatal(err)
	}
	w = evidenceRequest(t, h, "/api/evidence?incident_id="+inc.ID, viewer)
	if w.Code != http.StatusRequestEntityTooLarge {
		t.Fatalf("incident over row cap = %d %s, want 413", w.Code, w.Body)
	}
	if strings.TrimSpace(w.Body.String()) != fmt.Sprintf(`{"error":"evidence exceeds maximum row count of %d"}`, evidenceRowCap) {
		t.Fatalf("incident row cap body = %s", w.Body)
	}
}

func TestEvidenceIncidentRejectsOversizedRange(t *testing.T) {
	now := time.Date(2026, 2, 2, 12, 0, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{
		Name: "old rule", Filter: store.AlarmFilter{Category: "login"}, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 60, NotifyChannel: "log", Enabled: true,
	}, now.Add(-500*24*time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	opened := now.Add(-400 * 24 * time.Hour)
	inc, err := st.OpenIncident(ctx, rule.ID, `{"principal":"alice"}`, 1, opened, opened)
	if err != nil {
		t.Fatal(err)
	}
	viewer := viewerToken(t, st)
	w := evidenceRequest(t, h, "/api/evidence?incident_id="+inc.ID, viewer)
	if w.Code != http.StatusUnprocessableEntity {
		t.Fatalf("incident oversized range = %d %s, want 422", w.Code, w.Body)
	}
	if strings.TrimSpace(w.Body.String()) != `{"error":"range must be at most 366 days"}` {
		t.Fatalf("incident oversized range body = %s", w.Body)
	}
}

func TestEvidenceValidationAndViewerAccess(t *testing.T) {
	now := time.Date(2026, 2, 2, 12, 0, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	seedEvidenceEvents(t, st)
	viewer := viewerToken(t, st)
	for _, target := range []string{
		"/api/evidence",
		"/api/evidence?from=2026-02-01T00:00:00Z",
		"/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z&incident_id=x",
		"/api/evidence?from=bad&to=2026-02-02T00:00:00Z",
		"/api/evidence?from=2026-02-02T00:00:00Z&to=2026-02-01T00:00:00Z",
		"/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z&category=bogus",
		"/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z&include_batches=2",
		"/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z&bogus=1",
	} {
		if w := evidenceRequest(t, h, target, viewer); w.Code != http.StatusBadRequest {
			t.Errorf("%s = %d %s, want 400", target, w.Code, w.Body)
		}
	}
	// Viewer may call GET; unauthenticated is 401.
	target := "/api/evidence?from=2026-02-01T00:00:00Z&to=2026-02-02T00:00:00Z"
	if w := evidenceRequest(t, h, target, viewer); w.Code != http.StatusOK {
		t.Fatalf("viewer = %d %s", w.Code, w.Body)
	}
	if w := evidenceRequest(t, h, target, "wrong"); w.Code != http.StatusUnauthorized {
		t.Fatalf("bad token = %d", w.Code)
	}
}

type scheduleJSON struct {
	ID         string   `json:"id"`
	Name       string   `json:"name"`
	Kind       string   `json:"kind"`
	InstanceID string   `json:"instance_id"`
	Range      string   `json:"range"`
	Cadence    string   `json:"cadence"`
	Weekday    *int     `json:"weekday"`
	TimeOfDay  string   `json:"time_of_day"`
	Format     string   `json:"format"`
	ChannelIDs []string `json:"channel_ids"`
	Enabled    bool     `json:"enabled"`
	LastRunAt  *string  `json:"last_run_at"`
	LastStatus string   `json:"last_status"`
	LastFile   string   `json:"last_file"`
	CreatedBy  string   `json:"created_by"`
}

func TestReportSchedulesAPICRUDAndLatest(t *testing.T) {
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	h, st, dataDir := newEvidenceEnv(t, now)
	ctx := context.Background()
	seedTestInstance(t, st, "i1")
	ch, err := st.CreateNotificationChannel(ctx, archiveMasterKey, store.NotificationChannel{Name: "Ops", Type: store.ChannelEmail, Recipients: []string{"ops@example.com"}}, now)
	if err != nil {
		t.Fatal(err)
	}
	viewer := viewerToken(t, st)
	if w := doAuth(h, "GET", "/api/report-schedules", "", "Bearer "+viewer); w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("viewer list = %d %s", w.Code, w.Body)
	}
	body := `{"name":"Daily ops","kind":"instance","instance_id":"i1","range":"7d","cadence":"daily","time_of_day":"09:00","format":"csv","channel_ids":["` + ch.ID + `"]}`
	if w := doAuth(h, "POST", "/api/report-schedules", body, "Bearer "+viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer create = %d %s, want 403", w.Code, w.Body)
	}
	w := doAuth(h, "POST", "/api/report-schedules", body, "Bearer "+testAdminToken)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	s := decode[scheduleJSON](t, w)
	if s.ID == "" || s.Name != "Daily ops" || s.Kind != "instance" || s.InstanceID != "i1" || s.Range != "7d" ||
		s.Cadence != "daily" || s.Weekday != nil || s.TimeOfDay != "09:00" || s.Format != "csv" ||
		len(s.ChannelIDs) != 1 || s.ChannelIDs[0] != ch.ID || !s.Enabled || s.CreatedBy == "" ||
		s.LastRunAt != nil || s.LastStatus != "" {
		t.Fatalf("created = %+v", s)
	}
	if w := doAuth(h, "GET", "/api/report-schedules", "", "Bearer "+viewer); w.Code != http.StatusOK {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	// Validation errors leave stored state intact.
	for _, bad := range []string{
		`{"name":"","kind":"instance","range":"7d","cadence":"daily","time_of_day":"09:00","format":"csv","channel_ids":[]}`,
		`{"name":"x","kind":"trends","range":"7d","cadence":"daily","time_of_day":"09:00","format":"csv","channel_ids":[]}`,
		`{"name":"x","kind":"instance","range":"today","cadence":"daily","time_of_day":"09:00","format":"csv","channel_ids":[]}`,
		`{"name":"x","kind":"instance","range":"7d","cadence":"weekly","time_of_day":"09:00","format":"csv","channel_ids":[]}`,
		`{"name":"x","kind":"instance","range":"7d","cadence":"weekly","weekday":7,"time_of_day":"09:00","format":"csv","channel_ids":[]}`,
		`{"name":"x","kind":"instance","range":"7d","cadence":"daily","time_of_day":"9:00","format":"csv","channel_ids":[]}`,
		`{"name":"x","kind":"instance","range":"7d","cadence":"daily","time_of_day":"09:00","format":"xlsx","channel_ids":[]}`,
		`{"name":"x","kind":"instance","range":"7d","cadence":"daily","time_of_day":"09:00","format":"csv","channel_ids":["missing"]}`,
	} {
		if w := doAuth(h, "POST", "/api/report-schedules", bad, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
			t.Errorf("bad create %s = %d %s, want 400", bad, w.Code, w.Body)
		}
	}
	// Partial PUT keeps unspecified fields, can switch cadence and clear weekday.
	w = doAuth(h, "PUT", "/api/report-schedules/"+s.ID, `{"name":"Renamed","enabled":false}`, "Bearer "+testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("partial update = %d %s", w.Code, w.Body)
	}
	s2 := decode[scheduleJSON](t, w)
	if s2.Name != "Renamed" || s2.Enabled || s2.Kind != "instance" || s2.Range != "7d" ||
		s2.TimeOfDay != "09:00" || len(s2.ChannelIDs) != 1 {
		t.Fatalf("partial update = %+v", s2)
	}
	w = doAuth(h, "PUT", "/api/report-schedules/"+s.ID, `{"cadence":"weekly","weekday":1}`, "Bearer "+testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("weekly update = %d %s", w.Code, w.Body)
	}
	s2 = decode[scheduleJSON](t, w)
	if s2.Weekday == nil || *s2.Weekday != 1 {
		t.Fatalf("weekly weekday = %+v", s2)
	}
	w = doAuth(h, "PUT", "/api/report-schedules/"+s.ID, `{"cadence":"daily","weekday":null}`, "Bearer "+testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("daily update = %d %s", w.Code, w.Body)
	}
	if s2 = decode[scheduleJSON](t, w); s2.Weekday != nil {
		t.Fatalf("weekday not cleared: %+v", s2)
	}
	if w := doAuth(h, "PUT", "/api/report-schedules/"+s.ID, `{"kind":"bogus"}`, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
		t.Fatalf("invalid update = %d %s", w.Code, w.Body)
	}
	if w := doAuth(h, "PUT", "/api/report-schedules/nope", `{"name":"x"}`, "Bearer "+testAdminToken); w.Code != http.StatusNotFound {
		t.Fatalf("unknown update = %d %s", w.Code, w.Body)
	}
	// Latest before any run is 404.
	if w := doAuth(h, "GET", "/api/report-schedules/"+s.ID+"/latest", "", "Bearer "+viewer); w.Code != http.StatusNotFound {
		t.Fatalf("latest before run = %d %s", w.Code, w.Body)
	}
	path := dataDir + "/report-runs/" + s.ID + "/20260302T090000Z.csv"
	if err := writeRunFile(path, []byte("a,b\n1,2\n")); err != nil {
		t.Fatal(err)
	}
	if err := st.UpdateReportScheduleRun(ctx, s.ID, now, "ok", path); err != nil {
		t.Fatal(err)
	}
	w = doAuth(h, "GET", "/api/report-schedules/"+s.ID+"/latest", "", "Bearer "+viewer)
	if w.Code != http.StatusOK {
		t.Fatalf("latest = %d %s", w.Code, w.Body)
	}
	if ct := w.Header().Get("Content-Type"); !strings.HasPrefix(ct, "text/csv") {
		t.Fatalf("latest content type = %q", ct)
	}
	if cd := w.Header().Get("Content-Disposition"); !strings.Contains(cd, "attachment") || !strings.Contains(cd, "20260302T090000Z.csv") {
		t.Fatalf("latest disposition = %q", cd)
	}
	if w.Body.String() != "a,b\n1,2\n" {
		t.Fatalf("latest body = %q", w.Body.String())
	}
	if w := doAuth(h, "DELETE", "/api/report-schedules/"+s.ID, "", "Bearer "+viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer delete = %d %s", w.Code, w.Body)
	}
	if w := doAuth(h, "DELETE", "/api/report-schedules/"+s.ID, "", "Bearer "+testAdminToken); w.Code != http.StatusNoContent {
		t.Fatalf("delete = %d %s", w.Code, w.Body)
	}
	if w := doAuth(h, "DELETE", "/api/report-schedules/"+s.ID, "", "Bearer "+testAdminToken); w.Code != http.StatusNotFound {
		t.Fatalf("delete again = %d %s", w.Code, w.Body)
	}
	_ = strconv.Itoa
}

func TestReportSchedulesKindsPrincipalAndRiskAccepted(t *testing.T) {
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	ch, err := st.CreateNotificationChannel(context.Background(), archiveMasterKey, store.NotificationChannel{Name: "Hook", Type: store.ChannelWebhook, URL: "https://example.com/hook"}, now)
	if err != nil {
		t.Fatal(err)
	}
	_ = slog.Default()
	for _, body := range []string{
		`{"name":"Principal report","kind":"principal","range":"30d","cadence":"daily","time_of_day":"08:00","format":"pdf","channel_ids":["` + ch.ID + `"]}`,
		`{"name":"Risk report","kind":"risk","range":"24h","cadence":"daily","time_of_day":"08:00","format":"csv","channel_ids":["` + ch.ID + `"]}`,
	} {
		if w := doAuth(h, "POST", "/api/report-schedules", body, "Bearer "+testAdminToken); w.Code != http.StatusCreated {
			t.Fatalf("create %s = %d %s", body, w.Code, w.Body)
		}
	}
}
