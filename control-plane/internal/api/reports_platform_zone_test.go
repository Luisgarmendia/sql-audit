package api

import (
	"encoding/json"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

// Reports, exports and decisions without timezone use the platform setting, an
// explicit one wins, and a change applies to the very next report and
// notification.
func TestPlatformTimezoneDrivesReportsAndNotifications(t *testing.T) {
	s, st := zoneServer(t)
	zoneEvent(t, st, "now", "i1", time.Date(2026, 3, 9, 14, 0, 0, 0, time.UTC))
	if _, err := st.CreateReportDecision(t.Context(), store.ReportDecision{Scope: "principal", Subject: "alice",
		Status: "revisado", Author: "ana", CreatedAt: time.Date(2026, 3, 9, 15, 0, 0, 0, time.UTC)}); err != nil {
		t.Fatal(err)
	}
	var sent []byte
	hook := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		sent = make([]byte, r.ContentLength)
		_, _ = r.Body.Read(sent)
		w.WriteHeader(http.StatusOK)
	}))
	defer hook.Close()
	key := make([]byte, 32)
	ch, err := st.CreateNotificationChannel(t.Context(), key,
		store.NotificationChannel{Name: "t", Type: store.ChannelTeams, URL: hook.URL}, s.now())
	if err != nil {
		t.Fatal(err)
	}
	d := rules.NewDeliverer(nil)
	d.Client = &http.Client{Timeout: 5 * time.Second, Transport: &http.Transport{DialContext: (&net.Dialer{}).DialContext}}
	router := &rules.Router{Store: st, Deliverer: d, MasterKey: key, Logger: s.log}

	check := func(zone, local, notified string) {
		t.Helper()
		for name, c := range map[string]struct {
			h      http.HandlerFunc
			target string
		}{
			"principal": {s.handleReportPrincipal, "/api/reports/principal?principal=alice&range=today"},
			"instance":  {s.handleReportInstance, "/api/reports/instance?range=today"},
			"risk":      {s.handleReportRisk, "/api/reports/risk?preset=xp_cmdshell_use&range=today"},
		} {
			rng := zoneGet(t, s, c.h, c.target)["range"].(map[string]any)
			if rng["timezone"] != zone || rng["to_local"] != local {
				t.Errorf("%s range = %v, want %s %s", name, rng, zone, local)
			}
		}
		csv := exportRequest(t, s, "/api/reports/export?kind=instance&format=csv&range=today")
		if csv.Code != http.StatusOK || !strings.Contains(csv.Body.String(), "zona_horaria,"+zone) || !strings.Contains(csv.Body.String(), local) {
			t.Errorf("export = %d %s, want zone %s", csv.Code, csv.Body, zone)
		}
		list := zoneGet(t, s, s.handleReportDecisions, "/api/reports/decisions")
		want := time.Date(2026, 3, 9, 15, 0, 0, 0, time.UTC)
		loc, _ := time.LoadLocation(zone)
		if got := pick(t, list, "items", 0, "created_at_local"); got != want.In(loc).Format(time.RFC3339) {
			t.Errorf("decision created_at_local = %v in %s", got, zone)
		}
		explicit := zoneGet(t, s, s.handleReportInstance, "/api/reports/instance?range=today&timezone=America/New_York")
		if got := explicit["range"].(map[string]any)["timezone"]; got != "America/New_York" {
			t.Errorf("explicit timezone = %v", got)
		}
		sent = nil
		if res, err := router.Test(t.Context(), ch.ID, rules.Notification{Rule: store.AlarmRule{Name: "r"},
			OpenedAt: time.Date(2026, 3, 9, 16, 0, 0, 0, time.UTC)}); err != nil || res.Status != rules.ResultSent {
			t.Fatalf("notify = %+v %v", res, err)
		}
		if !json.Valid(sent) || !strings.Contains(string(sent), notified) {
			t.Errorf("notification = %s, want %s", sent, notified)
		}
	}
	check("America/Tegucigalpa", "2026-03-09T10:00:00-06:00", "2026-03-09 10:00:00 America/Tegucigalpa (UTC-06:00)")

	w := httptest.NewRecorder()
	r := httptest.NewRequest(http.MethodPut, "/api/settings/timezone", strings.NewReader(`{"timezone":"Asia/Kolkata"}`))
	s.handleTimezone(w, r)
	if w.Code != http.StatusOK {
		t.Fatalf("PUT = %d %s", w.Code, w.Body)
	}
	check("Asia/Kolkata", "2026-03-09T21:30:00+05:30", "2026-03-09 21:30:00 Asia/Kolkata (UTC+05:30)")

	if err := st.SaveTimeZone(t.Context(), "Mars/Olympus"); err != nil {
		t.Fatal(err)
	}
	check("America/Tegucigalpa", "2026-03-09T10:00:00-06:00", "2026-03-09 10:00:00 America/Tegucigalpa (UTC-06:00)")
}
