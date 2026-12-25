package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/store"
)

func seedTestInstance(t *testing.T, st *store.Store, id string) {
	t.Helper()
	if err := st.CreateInstance(context.Background(), store.InstanceRecord{
		ID: id, Name: id, Engine: "sql_server", Host: "localhost", Port: 1433,
		Environment: "dev", Categories: "login,ddl",
	}); err != nil {
		t.Fatalf("create instance %s: %v", id, err)
	}
}

func TestNotificationDeliveriesFiltersReportSource(t *testing.T) {
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	if err := st.RecordNotificationDelivery(context.Background(), store.NotificationDelivery{
		Source: store.DeliverySourceReport, SourceID: "sched1", Status: store.DeliverySent,
		Category: "ok", Message: "delivered", Attempts: 1, CreatedAt: now,
	}); err != nil {
		t.Fatal(err)
	}
	w := doAuth(h, "GET", "/api/notification-deliveries?source=report", "", "Bearer "+testAdminToken)
	if w.Code != http.StatusOK {
		t.Fatalf("source=report = %d %s", w.Code, w.Body)
	}
	var out struct {
		Items []map[string]any `json:"items"`
		Total int              `json:"total"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil {
		t.Fatal(err)
	}
	if out.Total != 1 || len(out.Items) != 1 || out.Items[0]["source"] != "report" || out.Items[0]["source_id"] != "sched1" {
		t.Fatalf("deliveries = %+v", out)
	}
	w = doAuth(h, "GET", "/api/notification-deliveries?source=bogus", "", "Bearer "+testAdminToken)
	if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), "report") {
		t.Fatalf("bad source = %d %s", w.Code, w.Body)
	}
}

func TestReportScheduleSelectorValidation(t *testing.T) {
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	h, st, _ := newEvidenceEnv(t, now)
	seedTestInstance(t, st, "i1")
	bad := []string{
		"{\"name\":\"R\",\"kind\":\"risk\",\"preset\":\"not_a_preset\",\"range\":\"24h\",\"cadence\":\"daily\",\"time_of_day\":\"09:00\",\"format\":\"csv\",\"channel_ids\":[]}",
		"{\"name\":\"P\",\"kind\":\"principal\",\"principal\":\"bad\\nname\",\"range\":\"24h\",\"cadence\":\"daily\",\"time_of_day\":\"09:00\",\"format\":\"csv\",\"channel_ids\":[]}",
		"{\"name\":\"P\",\"kind\":\"principal\",\"principal\":\"" + strings.Repeat("x", 300) + "\",\"range\":\"24h\",\"cadence\":\"daily\",\"time_of_day\":\"09:00\",\"format\":\"csv\",\"channel_ids\":[]}",
		"{\"name\":\"I\",\"kind\":\"instance\",\"instance_id\":\"missing\",\"range\":\"24h\",\"cadence\":\"daily\",\"time_of_day\":\"09:00\",\"format\":\"csv\",\"channel_ids\":[]}",
	}
	for _, body := range bad {
		if w := doAuth(h, "POST", "/api/report-schedules", body, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
			t.Errorf("POST %s = %d %s, want 400", body, w.Code, w.Body)
		}
	}
	if w := doAuth(h, "GET", "/api/report-schedules", "", "Bearer "+testAdminToken); strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("invalid schedules stored: %s", w.Body)
	}

	w := doAuth(h, "POST", "/api/report-schedules", "{\"name\":\"Risk\",\"kind\":\"risk\",\"preset\":\"brute_force_success\",\"instance_id\":\"i1\",\"range\":\"24h\",\"cadence\":\"daily\",\"time_of_day\":\"09:00\",\"format\":\"csv\",\"channel_ids\":[]}", "Bearer "+testAdminToken)
	if w.Code != http.StatusCreated {
		t.Fatalf("valid risk = %d %s", w.Code, w.Body)
	}
	risk := decode[scheduleJSON](t, w)
	for _, body := range []string{
		"{\"preset\":\"not_a_preset\"}",
		"{\"instance_id\":\"missing\"}",
	} {
		if w := doAuth(h, "PUT", "/api/report-schedules/"+risk.ID, body, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
			t.Errorf("PUT risk %s = %d %s, want 400", body, w.Code, w.Body)
		}
	}
	gotRisk, err := st.GetReportSchedule(context.Background(), risk.ID)
	if err != nil || gotRisk.Preset != "brute_force_success" || gotRisk.InstanceID != "i1" {
		t.Fatalf("risk changed after invalid updates: %+v, %v", gotRisk, err)
	}

	w = doAuth(h, "POST", "/api/report-schedules", "{\"name\":\"Principal\",\"kind\":\"principal\",\"principal\":\"alice*\",\"range\":\"30d\",\"cadence\":\"daily\",\"time_of_day\":\"08:00\",\"format\":\"pdf\",\"channel_ids\":[]}", "Bearer "+testAdminToken)
	if w.Code != http.StatusCreated {
		t.Fatalf("valid principal = %d %s", w.Code, w.Body)
	}
	principal := decode[scheduleJSON](t, w)
	for _, body := range []string{
		"{\"principal\":\"bad\\nname\"}",
		"{\"principal\":\"" + strings.Repeat("y", 300) + "\"}",
	} {
		if w := doAuth(h, "PUT", "/api/report-schedules/"+principal.ID, body, "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
			t.Errorf("PUT principal %s = %d %s, want 400", body, w.Code, w.Body)
		}
	}
	if w := doAuth(h, "PUT", "/api/report-schedules/"+principal.ID, "{\"name\":\"Principal 2\"}", "Bearer "+testAdminToken); w.Code != http.StatusOK {
		t.Fatalf("partial update = %d %s", w.Code, w.Body)
	}
	gotPrincipal, err := st.GetReportSchedule(context.Background(), principal.ID)
	if err != nil || gotPrincipal.Name != "Principal 2" || gotPrincipal.Principal != "alice*" {
		t.Fatalf("principal after invalid/partial updates = %+v, %v", gotPrincipal, err)
	}
}

func TestMaintenanceWindowUnknownInstanceRejected(t *testing.T) {
	now := time.Date(2026, 3, 1, 10, 30, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	seedTestInstance(t, st, "i1")
	body := "{\"instance_id\":\"i1\",\"starts_at\":\"2026-03-01T10:00:00Z\",\"ends_at\":\"2026-03-01T12:00:00Z\",\"note\":\"x\"}"
	if w := doAuth(h, "POST", "/api/maintenance-windows", "{\"instance_id\":\"missing\",\"starts_at\":\"2026-03-01T10:00:00Z\",\"ends_at\":\"2026-03-01T12:00:00Z\"}", "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
		t.Fatalf("unknown instance POST = %d %s, want 400", w.Code, w.Body)
	}
	w := doAuth(h, "POST", "/api/maintenance-windows", body, "Bearer "+testAdminToken)
	if w.Code != http.StatusCreated {
		t.Fatalf("valid POST = %d %s", w.Code, w.Body)
	}
	win := decode[maintenanceJSON](t, w)
	if w := doAuth(h, "PUT", "/api/maintenance-windows/"+win.ID, "{\"instance_id\":\"missing\"}", "Bearer "+testAdminToken); w.Code != http.StatusBadRequest {
		t.Fatalf("unknown instance PUT = %d %s, want 400", w.Code, w.Body)
	}
	got, err := st.GetMaintenanceWindow(context.Background(), win.ID)
	if err != nil || got.InstanceID == nil || *got.InstanceID != "i1" {
		t.Fatalf("window changed after invalid PUT: %+v, %v", got, err)
	}
	if w := doAuth(h, "PUT", "/api/maintenance-windows/"+win.ID, "{\"instance_id\":null}", "Bearer "+testAdminToken); w.Code != http.StatusOK {
		t.Fatalf("global PUT = %d %s", w.Code, w.Body)
	}
	got, _ = st.GetMaintenanceWindow(context.Background(), win.ID)
	if got.InstanceID != nil {
		t.Fatalf("window not global after null: %+v", got)
	}
}
