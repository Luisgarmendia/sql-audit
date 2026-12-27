package api_test

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/stream"
)

func subscribeHub(t *testing.T, hub *stream.Hub, topics ...string) *stream.Subscriber {
	t.Helper()
	sub, err := hub.Subscribe(stream.SubscribeOptions{Topics: topics})
	if err != nil {
		t.Fatalf("subscribe hub: %v", err)
	}
	t.Cleanup(func() { hub.Unsubscribe(sub.Sub) })
	return sub.Sub
}

func nextHubEvent(t *testing.T, sub *stream.Subscriber, timeout time.Duration) stream.Event {
	t.Helper()
	select {
	case ev := <-sub.Events():
		return ev
	case <-time.After(timeout):
		t.Fatal("timed out waiting for hub event")
		return stream.Event{}
	}
}

func assertNoHubEvent(t *testing.T, sub *stream.Subscriber) {
	t.Helper()
	select {
	case ev := <-sub.Events():
		t.Fatalf("unexpected hub event: %+v", ev)
	case <-time.After(25 * time.Millisecond):
	}
}

func TestIncidentHooksPublishEvents(t *testing.T) {
	hub := newStreamHub(t)
	h, st := newStreamHandler(t, hub)
	w := alarmReq(h, http.MethodPost, "/api/alarm-rules", s5Rule)
	if w.Code != http.StatusCreated {
		t.Fatalf("create rule = %d %s", w.Code, w.Body)
	}
	var rule struct {
		ID   string `json:"id"`
		Name string `json:"name"`
	}
	if err := json.Unmarshal(w.Body.Bytes(), &rule); err != nil {
		t.Fatal(err)
	}
	at := time.Date(2026, 6, 1, 10, 0, 0, 0, time.UTC)
	inc, err := st.OpenIncident(context.Background(), rule.ID, `{"principal":"alice","instance_id":"i1"}`, 4, at, at)
	if err != nil {
		t.Fatal(err)
	}
	sub := subscribeHub(t, hub, "alarms")

	ack := alarmReq(h, http.MethodPost, "/api/incidents/"+inc.ID+"/ack", "")
	if ack.Code != http.StatusOK {
		t.Fatalf("ack = %d %s", ack.Code, ack.Body)
	}
	ev := nextHubEvent(t, sub, time.Second)
	if ev.Type != "incident.acknowledged" {
		t.Fatalf("ack event type = %q, want incident.acknowledged", ev.Type)
	}
	if ev.Data["incident_id"] != inc.ID || ev.Data["rule_id"] != rule.ID || ev.Data["rule_name"] != rule.Name ||
		ev.Data["status"] != "ack" || ev.Data["event_count"] != 4 {
		t.Fatalf("ack payload = %#v", ev.Data)
	}

	resolve := alarmReq(h, http.MethodPost, "/api/incidents/"+inc.ID+"/resolve", "")
	if resolve.Code != http.StatusOK {
		t.Fatalf("resolve = %d %s", resolve.Code, resolve.Body)
	}
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "incident.closed" || ev.Data["status"] != "resolved" || ev.Data["event_count"] != 4 {
		t.Fatalf("resolve event = %q %#v", ev.Type, ev.Data)
	}

	note := alarmReq(h, http.MethodPost, "/api/incidents/"+inc.ID+"/notes", `{"text":"reviewed"}`)
	if note.Code != http.StatusCreated {
		t.Fatalf("note = %d %s", note.Code, note.Body)
	}
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "incident.updated" || ev.Data["incident_id"] != inc.ID ||
		ev.Data["status"] != "resolved" || ev.Data["event_count"] != 4 {
		t.Fatalf("note event = %q %#v", ev.Type, ev.Data)
	}
}

func TestSecurityAndSettingsHooksPublishEvents(t *testing.T) {
	hub := newStreamHub(t)
	key := bytes.Repeat([]byte{6}, 32)
	h, _ := newStreamHandler(t, hub, api.WithSMTPSettings(rules.NewSMTPSettings(rules.SMTPConfig{}), key))
	sub := subscribeHub(t, hub, "settings", "security")

	// Rejected input must not publish anything.
	if w := alarmReq(h, http.MethodPut, "/api/settings/timezone", `{"timezone":"Not/AZone"}`); w.Code != http.StatusBadRequest {
		t.Fatalf("invalid timezone = %d %s", w.Code, w.Body)
	}
	assertNoHubEvent(t, sub)

	if w := alarmReq(h, http.MethodPut, "/api/settings/timezone", `{"timezone":"UTC"}`); w.Code != http.StatusOK {
		t.Fatalf("timezone = %d %s", w.Code, w.Body)
	}
	ev := nextHubEvent(t, sub, time.Second)
	if ev.Type != "settings.changed" || ev.Data["scope"] != "timezone" {
		t.Fatalf("timezone event = %q %#v", ev.Type, ev.Data)
	}

	if w := alarmReq(h, http.MethodPut, "/api/settings/archive", `{"enabled":false,"destination":""}`); w.Code != http.StatusOK {
		t.Fatalf("archive settings = %d %s", w.Code, w.Body)
	}
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "settings.changed" || ev.Data["scope"] != "archive" {
		t.Fatalf("archive event = %q %#v", ev.Type, ev.Data)
	}

	dest := t.TempDir()
	body := putBackupScheduleBody(t, map[string]any{
		"enabled": false, "cadence": "daily", "weekday": nil,
		"time_of_day": "00:00", "destination": dest, "retention_count": 3,
	})
	if w := backupScheduleReq(h, http.MethodPut, "/api/backup-schedule", body, testAdminToken); w.Code != http.StatusOK {
		t.Fatalf("backup schedule = %d %s", w.Code, w.Body)
	}
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "settings.changed" || ev.Data["scope"] != "backup" {
		t.Fatalf("backup schedule event = %q %#v", ev.Type, ev.Data)
	}

	if w := alarmReq(h, http.MethodPut, "/api/settings/smtp", `{"host":""}`); w.Code != http.StatusOK {
		t.Fatalf("smtp settings = %d %s", w.Code, w.Body)
	}
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "settings.changed" || ev.Data["scope"] != "smtp" {
		t.Fatalf("smtp event = %q %#v", ev.Type, ev.Data)
	}

	if w := alarmReq(h, http.MethodPut, "/api/settings/health", `{"channel_ids":[]}`); w.Code != http.StatusOK {
		t.Fatalf("health settings = %d %s", w.Code, w.Body)
	}
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "settings.changed" || ev.Data["scope"] != "health" {
		t.Fatalf("health event = %q %#v", ev.Type, ev.Data)
	}

	created := alarmReq(h, http.MethodPost, "/api/auth/tokens", `{"name":"hook","scope":"read"}`)
	if created.Code != http.StatusCreated {
		t.Fatalf("create token = %d %s", created.Code, created.Body)
	}
	out := decodeInto[apiTokenOut](t, created.Body.Bytes())
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "security.changed" || ev.Data["scope"] != "token" || ev.Data["action"] != "created" {
		t.Fatalf("token create event = %q %#v", ev.Type, ev.Data)
	}
	if w := alarmReq(h, http.MethodDelete, "/api/auth/tokens/"+out.Token.ID, ""); w.Code != http.StatusOK {
		t.Fatalf("revoke token = %d %s", w.Code, w.Body)
	}
	ev = nextHubEvent(t, sub, time.Second)
	if ev.Type != "security.changed" || ev.Data["scope"] != "token" || ev.Data["action"] != "revoked" {
		t.Fatalf("token revoke event = %q %#v", ev.Type, ev.Data)
	}
}
