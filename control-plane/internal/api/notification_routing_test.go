package api_test

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

type ruleChannelsJSON struct {
	ID            string `json:"id"`
	NotifyChannel string `json:"notify_channel"`
	NotifyTarget  string `json:"notify_target"`
	Channels      []struct {
		ID   string `json:"id"`
		Name string `json:"name"`
		Type string `json:"type"`
	} `json:"channels"`
}

func ruleBody(extra string) string {
	return `{"name":"r","filter":{"category":"login"},"group_by":["principal"],"threshold":5,"window_seconds":60` + extra + `}`
}

func TestAlarmRuleChannelIDs(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	a := createChannel(t, h, `{"name":"A","type":"webhook","url":"https://h.example.com/a"}`)
	b := createChannel(t, h, `{"name":"B","type":"email","recipients":["ops@x.com"]}`)

	w := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"channel_ids":["`+b.ID+`","`+a.ID+`"]`))
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	rule := decode[ruleChannelsJSON](t, w)
	if len(rule.Channels) != 2 || rule.Channels[0].ID != a.ID || rule.Channels[0].Name != "A" || rule.Channels[0].Type != "webhook" ||
		rule.Channels[1].ID != b.ID || rule.NotifyChannel != "log" || rule.NotifyTarget != "" {
		t.Fatalf("created rule = %+v", rule)
	}
	if ids, _ := st.RuleChannelIDs(context.Background(), rule.ID); len(ids) != 2 {
		t.Fatalf("stored links = %v", ids)
	}
	if list := decode[[]ruleChannelsJSON](t, alarmReq(h, "GET", "/api/alarm-rules", "")); len(list) != 1 || len(list[0].Channels) != 2 {
		t.Fatalf("list = %+v", list)
	}
	// A rule without channels answers an empty array, not null.
	w = alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"notify_channel":"log"`))
	if !strings.Contains(w.Body.String(), `"channels":[]`) {
		t.Fatalf("no-channel rule = %s", w.Body)
	}

	// PUT replaces the channels; channel_ids [] clears them.
	put := func(id, extra string) *httptest.ResponseRecorder {
		return alarmReq(h, "PUT", "/api/alarm-rules/"+id, ruleBody(extra))
	}
	if w := put(rule.ID, `,"channel_ids":["`+b.ID+`"]`); w.Code != 200 || len(decode[ruleChannelsJSON](t, w).Channels) != 1 {
		t.Fatalf("PUT one channel = %d %s", w.Code, w.Body)
	}
	if w := put(rule.ID, `,"channel_ids":[]`); w.Code != 200 || len(decode[ruleChannelsJSON](t, w).Channels) != 0 {
		t.Fatalf("PUT clear = %d %s", w.Code, w.Body)
	}

	// Unknown channels are rejected and change nothing.
	if w := put(rule.ID, `,"channel_ids":["`+a.ID+`"]`); w.Code != 200 {
		t.Fatalf("PUT = %d", w.Code)
	}
	before := len(decode[[]ruleChannelsJSON](t, alarmReq(h, "GET", "/api/alarm-rules", "")))
	if w := put(rule.ID, `,"channel_ids":["`+b.ID+`","nope"]`); w.Code != http.StatusBadRequest {
		t.Fatalf("PUT unknown = %d %s", w.Code, w.Body)
	}
	if ids, _ := st.RuleChannelIDs(context.Background(), rule.ID); len(ids) != 1 || ids[0] != a.ID {
		t.Fatalf("rejected PUT changed links: %v", ids)
	}
	if w := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"channel_ids":["nope"]`)); w.Code != http.StatusBadRequest {
		t.Fatalf("POST unknown = %d %s", w.Code, w.Body)
	}
	if after := len(decode[[]ruleChannelsJSON](t, alarmReq(h, "GET", "/api/alarm-rules", ""))); after != before {
		t.Fatalf("rejected create stored a rule: %d -> %d", before, after)
	}
	// An invalid rule with valid channels stores nothing either.
	if w := alarmReq(h, "POST", "/api/alarm-rules", strings.Replace(ruleBody(`,"channel_ids":["`+a.ID+`"]`), `"threshold":5`, `"threshold":0`, 1)); w.Code != http.StatusBadRequest {
		t.Fatalf("invalid rule = %d", w.Code)
	}

	// PATCH keeps the channels in its answer.
	if w := alarmReq(h, "PATCH", "/api/alarm-rules/"+rule.ID, `{"enabled":false}`); len(decode[ruleChannelsJSON](t, w).Channels) != 1 {
		t.Fatalf("PATCH = %s", w.Body)
	}
	// Deleting the rule drops its links and frees the channel.
	if w := alarmReq(h, "DELETE", channelsPath+"/"+a.ID, ""); w.Code != http.StatusConflict {
		t.Fatalf("delete in-use channel = %d", w.Code)
	}
	if w := alarmReq(h, "DELETE", "/api/alarm-rules/"+rule.ID, ""); w.Code != http.StatusNoContent {
		t.Fatalf("delete rule = %d", w.Code)
	}
	if w := alarmReq(h, "DELETE", channelsPath+"/"+a.ID, ""); w.Code != http.StatusNoContent {
		t.Fatalf("delete freed channel = %d %s", w.Code, w.Body)
	}
}

func TestAlarmRuleLegacyNotifyIsConvertedToChannels(t *testing.T) {
	h, st, _ := newChannelHandler(t, rules.NewSMTPSettings(rules.SMTPConfig{Host: "smtp.example.com"}))
	ctx := context.Background()
	const hook = "https://hooks.slack.com/services/T000/B000/SECRETTOKEN"
	w1 := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"notify_channel":"slack","notify_target":"`+hook+`"`))
	w2 := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"notify_channel":"slack","notify_target":"`+hook+`"`))
	if w1.Code != http.StatusCreated || w2.Code != http.StatusCreated {
		t.Fatalf("create = %d %d: %s %s", w1.Code, w2.Code, w1.Body, w2.Body)
	}
	r1, r2 := decode[ruleChannelsJSON](t, w1), decode[ruleChannelsJSON](t, w2)
	if len(r1.Channels) != 1 || len(r2.Channels) != 1 || r1.Channels[0].ID != r2.Channels[0].ID ||
		r1.Channels[0].Name != "Slack – hooks.slack.com" || r1.Channels[0].Type != "slack" {
		t.Fatalf("channels = %+v %+v, want one shared Slack channel", r1.Channels, r2.Channels)
	}
	if r1.NotifyChannel != "slack" || r1.NotifyTarget != "" {
		t.Fatalf("legacy fields = %q %q, the URL target must be hidden", r1.NotifyChannel, r1.NotifyTarget)
	}
	for _, body := range []string{w1.Body.String(), alarmReq(h, "GET", "/api/alarm-rules", "").Body.String()} {
		if strings.Contains(body, "SECRETTOKEN") || strings.Contains(body, "/services/") {
			t.Fatalf("response leaks the url: %s", body)
		}
	}
	if o, err := st.OpenNotificationChannel(ctx, channelMasterKey, r1.Channels[0].ID); err != nil || o.URL != hook {
		t.Fatalf("sealed url = %q, %v", o.URL, err)
	}
	if rule, _ := st.GetRule(ctx, r1.ID); rule.NotifyTarget != "" {
		t.Fatalf("the url was stored in plaintext: %q", rule.NotifyTarget)
	}
	if list, _ := st.ListNotificationChannels(ctx); len(list) != 1 {
		t.Fatalf("channels = %d, want 1", len(list))
	}

	// Email targets stay visible, become an email channel and combine with channel_ids.
	extra := createChannel(t, h, `{"name":"Extra","type":"webhook","url":"https://h.example.com/x"}`)
	w := alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"notify_channel":"email","notify_target":"ops@x.com","channel_ids":["`+extra.ID+`"]`))
	r3 := decode[ruleChannelsJSON](t, w)
	if w.Code != http.StatusCreated || r3.NotifyTarget != "ops@x.com" || len(r3.Channels) != 2 {
		t.Fatalf("email + ids = %d %s", w.Code, w.Body)
	}
	// With channel_ids present, a legacy channel without a target is ignored.
	w = alarmReq(h, "PUT", "/api/alarm-rules/"+r3.ID, ruleBody(`,"notify_channel":"slack","channel_ids":["`+extra.ID+`"]`))
	if r4 := decode[ruleChannelsJSON](t, w); w.Code != 200 || len(r4.Channels) != 1 || r4.NotifyChannel != "log" {
		t.Fatalf("PUT ids + empty legacy = %d %s", w.Code, w.Body)
	}
	// A legacy "log" PUT clears the channels.
	w = alarmReq(h, "PUT", "/api/alarm-rules/"+r3.ID, ruleBody(`,"notify_channel":"log"`))
	if r5 := decode[ruleChannelsJSON](t, w); w.Code != 200 || len(r5.Channels) != 0 {
		t.Fatalf("PUT log = %d %s", w.Code, w.Body)
	}
	// Invalid legacy targets are still rejected without side effects.
	n := len(mustChannels(t, st))
	for _, body := range []string{
		ruleBody(`,"notify_channel":"slack","notify_target":"https://"`),
		ruleBody(`,"notify_channel":"webhook","notify_target":"ftp://x"`),
		ruleBody(`,"notify_channel":"sms","channel_ids":[]`),
		ruleBody(`,"notify_channel":"slack"`),
	} {
		if w := alarmReq(h, "POST", "/api/alarm-rules", body); w.Code != http.StatusBadRequest {
			t.Fatalf("%s = %d %s, want 400", body, w.Code, w.Body)
		}
	}
	if len(mustChannels(t, st)) != n {
		t.Fatal("rejected legacy writes created channels")
	}
}

func mustChannels(t *testing.T, st *store.Store) []store.NotificationChannel {
	t.Helper()
	list, err := st.ListNotificationChannels(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	return list
}

func TestDeleteChannelInUseReturns409WithUsers(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	ch := createChannel(t, h, `{"name":"Shared","type":"webhook","url":"https://h.example.com/a"}`)
	r := decode[ruleChannelsJSON](t, alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"channel_ids":["`+ch.ID+`"]`)))
	if w := alarmReq(h, "PUT", healthSettingsPath, `{"channel_ids":["`+ch.ID+`"]}`); w.Code != 200 {
		t.Fatalf("health PUT = %d", w.Code)
	}
	w := alarmReq(h, "DELETE", channelsPath+"/"+ch.ID, "")
	want := `{"error":"notification channel is in use and cannot be deleted","used_by":[{"kind":"rule","id":"` + r.ID + `","name":"r"},{"kind":"health"}]}`
	if w.Code != http.StatusConflict || strings.TrimSpace(w.Body.String()) != want {
		t.Fatalf("DELETE = %d %s\nwant %s", w.Code, w.Body, want)
	}
	if _, err := st.GetNotificationChannel(context.Background(), ch.ID); err != nil {
		t.Fatalf("blocked delete removed the channel: %v", err)
	}
	// Released from both users, it can be deleted.
	_ = alarmReq(h, "PUT", healthSettingsPath, `{"channel_ids":[]}`)
	_ = alarmReq(h, "DELETE", "/api/alarm-rules/"+r.ID, "")
	if w := alarmReq(h, "DELETE", channelsPath+"/"+ch.ID, ""); w.Code != http.StatusNoContent {
		t.Fatalf("DELETE released = %d %s", w.Code, w.Body)
	}
}

type deliveriesJSON struct {
	Items []struct {
		ID          string  `json:"id"`
		ChannelID   *string `json:"channel_id"`
		ChannelName *string `json:"channel_name"`
		Source      string  `json:"source"`
		SourceID    string  `json:"source_id"`
		Status      string  `json:"status"`
		Category    string  `json:"category"`
		Message     string  `json:"message"`
		Attempts    int     `json:"attempts"`
		CreatedAt   string  `json:"created_at"`
	} `json:"items"`
	Total int `json:"total"`
}

const deliveriesPath = "/api/notification-deliveries"

func TestNotificationDeliveriesEndpoint(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	ctx := context.Background()
	ch := createChannel(t, h, `{"name":"Ops","type":"webhook","url":"https://h.example.com/a"}`)
	t0 := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	for i, d := range []store.NotificationDelivery{
		{ChannelID: ch.ID, Source: "alarm", SourceID: "inc1", Status: "sent", Category: "ok", Message: "delivered", Attempts: 1},
		{ChannelID: ch.ID, Source: "health", SourceID: "ag1", Status: "failed", Category: "http_5xx", Message: "endpoint answered HTTP 500", Attempts: 3},
		{Source: "alarm", SourceID: "inc2", Status: "failed", Category: "configuration", Message: "notification channel no longer exists"},
	} {
		d.CreatedAt = t0.Add(time.Duration(i) * time.Minute)
		if err := st.RecordNotificationDelivery(ctx, d); err != nil {
			t.Fatal(err)
		}
	}
	list := func(q string) deliveriesJSON {
		t.Helper()
		w := alarmReq(h, "GET", deliveriesPath+q, "")
		if w.Code != 200 {
			t.Fatalf("GET %s = %d %s", q, w.Code, w.Body)
		}
		return decode[deliveriesJSON](t, w)
	}
	all := list("")
	if all.Total != 3 || len(all.Items) != 3 || all.Items[0].SourceID != "inc2" || all.Items[2].SourceID != "inc1" {
		t.Fatalf("all = %+v, want 3 newest first", all)
	}
	if first := all.Items[0]; first.ChannelID != nil || first.ChannelName != nil || first.Category != "configuration" {
		t.Fatalf("deleted-channel row = %+v", first)
	}
	if mid := all.Items[1]; mid.ChannelID == nil || *mid.ChannelID != ch.ID || *mid.ChannelName != "Ops" || mid.Attempts != 3 ||
		mid.Message != "endpoint answered HTTP 500" || mid.CreatedAt != "2026-03-01T10:01:00Z" || mid.ID == "" {
		t.Fatalf("row = %+v", mid)
	}
	for q, want := range map[string]int{
		"?status=failed": 2, "?status=sent": 1, "?status=suppressed": 0, "?source=alarm": 2, "?source=health": 1,
		"?channel_id=" + ch.ID: 2, "?status=failed&source=alarm": 1, "?channel_id=" + ch.ID + "&status=sent": 1,
	} {
		if got := list(q); got.Total != want || len(got.Items) != want {
			t.Fatalf("%s: total %d items %d, want %d", q, got.Total, len(got.Items), want)
		}
	}
	if page := list("?limit=1&offset=1"); len(page.Items) != 1 || page.Total != 3 || page.Items[0].SourceID != "ag1" {
		t.Fatalf("page = %+v", page)
	}
	if page := list("?limit=2&offset=2"); len(page.Items) != 1 || page.Items[0].SourceID != "inc1" {
		t.Fatalf("last page = %+v", page)
	}
	if empty := list("?status=suppressed"); !strings.Contains(alarmReq(h, "GET", deliveriesPath+"?status=suppressed", "").Body.String(), `"items":[]`) || len(empty.Items) != 0 {
		t.Fatal("empty page must be an array")
	}
	for _, q := range []string{"?status=bogus", "?source=bogus", "?limit=0", "?limit=501", "?limit=x", "?offset=-1", "?offset=x"} {
		if w := alarmReq(h, "GET", deliveriesPath+q, ""); w.Code != http.StatusBadRequest {
			t.Fatalf("GET %s = %d, want 400", q, w.Code)
		}
	}
	if w := alarmReq(h, "POST", deliveriesPath, "{}"); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("POST = %d", w.Code)
	}
}

func TestNotificationDeliveriesAdminOnly(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", time.Now().UTC())
	if w := bearerReq(h, "GET", deliveriesPath, "", viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer = %d, want 403", w.Code)
	}
	if w := bearerReq(h, "GET", deliveriesPath, "", "wrong"); w.Code != http.StatusUnauthorized {
		t.Fatalf("bad token = %d, want 401", w.Code)
	}
	// No credentials at all, on a handler that does not add the test token.
	raw := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)
	for _, target := range []string{deliveriesPath, channelsPath, channelsPath + "/x", healthSettingsPath} {
		r := httptest.NewRequest("GET", target, nil)
		r.Host = "127.0.0.1:8080"
		w := httptest.NewRecorder()
		raw.ServeHTTP(w, r)
		if w.Code != http.StatusUnauthorized {
			t.Fatalf("no auth GET %s = %d, want 401", target, w.Code)
		}
	}
}

func TestChannelTestIsRecordedInTheHistory(t *testing.T) {
	var hits int
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { hits++ }))
	defer srv.Close()
	h, st, _ := newChannelHandler(t, nil)
	ch := createChannelStored(t, st, store.NotificationChannel{Name: "T", Type: store.ChannelSlack, URL: srv.URL + "/SECRETTOKEN"})
	if w := alarmReq(h, "POST", channelsPath+"/"+ch.ID+"/test", ""); w.Code != 200 || hits != 1 {
		t.Fatalf("test = %d %s hits %d", w.Code, w.Body, hits)
	}
	w := alarmReq(h, "GET", deliveriesPath+"?source="+url.QueryEscape("test"), "")
	got := decode[deliveriesJSON](t, w)
	if len(got.Items) != 1 || got.Items[0].Status != "sent" || got.Items[0].Category != "ok" || got.Items[0].Attempts != 1 ||
		got.Items[0].SourceID != ch.ID || got.Items[0].ChannelID == nil || *got.Items[0].ChannelID != ch.ID {
		t.Fatalf("history = %s", w.Body)
	}
	if strings.Contains(w.Body.String(), "SECRETTOKEN") {
		t.Fatalf("history leaks the url: %s", w.Body)
	}
	// An unknown channel records nothing.
	_ = alarmReq(h, "POST", channelsPath+"/nope/test", "")
	if got := decode[deliveriesJSON](t, alarmReq(h, "GET", deliveriesPath, "")); got.Total != 1 {
		t.Fatalf("total = %d, want 1", got.Total)
	}
}

func TestChannelResponsesNeverLeakUserinfoOrQuery(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	ctx := context.Background()
	const secret = "https://bot:PASSWORD@hooks.example.com/services/T/B?token=QUERYTOKEN"
	ch := createChannel(t, h, `{"name":"S","type":"slack","url":"`+secret+`"}`)
	if ch.URLHost != "hooks.example.com" {
		t.Fatalf("url_host = %q, want the bare host", ch.URLHost)
	}
	for _, body := range []string{`{"name":"S2","type":"slack"}`, `{"name":"S3","type":"slack","url":""}`} {
		w := alarmReq(h, "PUT", channelsPath+"/"+ch.ID, body)
		if w.Code != 200 {
			t.Fatalf("PUT %s = %d %s", body, w.Code, w.Body)
		}
		for _, leak := range []string{"PASSWORD", "QUERYTOKEN", "bot:"} {
			if strings.Contains(w.Body.String(), leak) {
				t.Fatalf("response leaks %q: %s", leak, w.Body)
			}
		}
	}
	if o, _ := st.OpenNotificationChannel(ctx, channelMasterKey, ch.ID); o.URL != secret {
		t.Fatalf("url = %q", o.URL)
	}
}

func TestAlarmRulePutWithoutNotifyFieldsKeepsChannels(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	a := createChannel(t, h, `{"name":"A","type":"webhook","url":"https://h.example.com/a"}`)
	b := createChannel(t, h, `{"name":"B","type":"email","recipients":["ops@x.com"]}`)
	rule := decode[ruleChannelsJSON](t, alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"channel_ids":["`+a.ID+`","`+b.ID+`"]`)))
	w := alarmReq(h, "PUT", "/api/alarm-rules/"+rule.ID, strings.Replace(ruleBody(""), `"name":"r"`, `"name":"renamed"`, 1))
	if got := decode[ruleChannelsJSON](t, w); w.Code != 200 || len(got.Channels) != 2 {
		t.Fatalf("PUT without notify fields = %d %s, want 200 with both channels kept", w.Code, w.Body)
	}
	if ids, _ := st.RuleChannelIDs(context.Background(), rule.ID); len(ids) != 2 {
		t.Fatalf("links after PUT = %v", ids)
	}
	if r, _ := st.GetRule(context.Background(), rule.ID); r.Name != "renamed" {
		t.Fatalf("rule not updated: %+v", r)
	}
	// An explicit empty list still clears.
	if w := alarmReq(h, "PUT", "/api/alarm-rules/"+rule.ID, ruleBody(`,"channel_ids":[]`)); len(decode[ruleChannelsJSON](t, w).Channels) != 0 {
		t.Fatalf("channel_ids [] = %s", w.Body)
	}
}

func TestLegacySlackPutNeverExposesOrStoresTheURL(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	const hook = "https://hooks.slack.com/services/T000/B000/SECRETTOKEN"
	rule := decode[ruleChannelsJSON](t, alarmReq(h, "POST", "/api/alarm-rules", ruleBody(`,"notify_channel":"log"`)))
	w := alarmReq(h, "PUT", "/api/alarm-rules/"+rule.ID, ruleBody(`,"notify_channel":"slack","notify_target":"`+hook+`"`))
	if w.Code != 200 {
		t.Fatalf("PUT = %d %s", w.Code, w.Body)
	}
	for _, body := range []string{w.Body.String(), alarmReq(h, "GET", "/api/alarm-rules", "").Body.String(), alarmReq(h, "GET", channelsPath, "").Body.String()} {
		if strings.Contains(body, "SECRETTOKEN") || strings.Contains(body, "/services/") {
			t.Fatalf("response leaks the url: %s", body)
		}
	}
	if got, _ := st.GetRule(context.Background(), rule.ID); got.NotifyTarget != "" || got.NotifyChannel != "slack" {
		t.Fatalf("stored rule = %+v, want notify_target empty", got)
	}
}
