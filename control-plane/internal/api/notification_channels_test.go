package api_test

import (
	"bytes"
	"context"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

const channelsPath = "/api/notification-channels"

var channelMasterKey = bytes.Repeat([]byte{5}, 32)

type channelJSON struct {
	ID         string   `json:"id"`
	Name       string   `json:"name"`
	Type       string   `json:"type"`
	Recipients []string `json:"recipients"`
	URLHost    string   `json:"url_host"`
	URLSet     bool     `json:"url_set"`
	Enabled    bool     `json:"enabled"`
	CreatedAt  string   `json:"created_at"`
	UpdatedAt  string   `json:"updated_at"`
}

// channelLoopbackClient lets API tests reach httptest servers on 127.0.0.1
// through the exported Deliverer.Client field; production constructors keep
// the netguard transport.
func channelLoopbackClient() *http.Client {
	return &http.Client{Timeout: 5 * time.Second, Transport: &http.Transport{DialContext: (&net.Dialer{}).DialContext}}
}

func newChannelHandler(t *testing.T, smtp *rules.SMTPSettings) (http.Handler, *store.Store, *bytes.Buffer) {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	if smtp == nil {
		smtp = rules.NewSMTPSettings(rules.SMTPConfig{})
	}
	d := rules.NewDeliverer(smtp)
	d.Client = channelLoopbackClient()
	d.Backoff = []time.Duration{time.Millisecond, time.Millisecond}
	return withToken(api.NewHandler(st, log, testAdminToken, api.WithSMTPSettings(smtp, channelMasterKey), api.WithDeliverer(d))), st, &logs
}

func createChannelStored(t *testing.T, st *store.Store, ch store.NotificationChannel) store.NotificationChannel {
	t.Helper()
	if ch.Name == "" {
		t.Fatal("stored channel needs a name")
	}
	out, err := st.CreateNotificationChannel(context.Background(), channelMasterKey, ch, time.Now().UTC())
	if err != nil {
		t.Fatalf("create stored channel %q: %v", ch.Name, err)
	}
	return out
}

func createChannel(t *testing.T, h http.Handler, body string) channelJSON {
	t.Helper()
	w := alarmReq(h, "POST", channelsPath, body)
	if w.Code != http.StatusCreated {
		t.Fatalf("POST %s = %d %s", body, w.Code, w.Body)
	}
	return decode[channelJSON](t, w)
}

func TestNotificationChannelsCRUD(t *testing.T) {
	h, st, logs := newChannelHandler(t, nil)
	if w := alarmReq(h, "GET", channelsPath, ""); w.Code != 200 || strings.TrimSpace(w.Body.String()) != "[]" {
		t.Fatalf("empty list = %d %q", w.Code, w.Body)
	}
	const secretURL = "https://hooks.slack.com/services/T000/B000/SECRETTOKEN"
	w := alarmReq(h, "POST", channelsPath, `{"name":"Ops Slack","type":"slack","url":"`+secretURL+`"}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	slack := decode[channelJSON](t, w)
	if slack.ID == "" || slack.Name != "Ops Slack" || slack.Type != "slack" || slack.URLHost != "hooks.slack.com" || !slack.URLSet ||
		!slack.Enabled || slack.Recipients == nil || len(slack.Recipients) != 0 || slack.CreatedAt == "" {
		t.Fatalf("created = %+v", slack)
	}
	mail := createChannel(t, h, `{"name":"DBAs","type":"email","recipients":["a@x.com","b@x.com"]}`)
	if mail.URLSet || mail.URLHost != "" || !mail.Enabled || len(mail.Recipients) != 2 {
		t.Fatalf("email = %+v", mail)
	}

	// Nothing the API says ever contains the URL or token.
	for _, r := range []*httptest.ResponseRecorder{w, alarmReq(h, "GET", channelsPath, ""), alarmReq(h, "GET", channelsPath+"/"+slack.ID, "")} {
		if r.Code >= 300 || strings.Contains(r.Body.String(), "SECRETTOKEN") || strings.Contains(r.Body.String(), "/services/") {
			t.Fatalf("response leaks the url: %d %s", r.Code, r.Body)
		}
	}
	if l := decode[[]channelJSON](t, alarmReq(h, "GET", channelsPath, "")); len(l) != 2 || l[0].Name != "DBAs" || l[1].Name != "Ops Slack" {
		t.Fatalf("list = %+v", l)
	}

	// PUT without url keeps the sealed one.
	w = alarmReq(h, "PUT", channelsPath+"/"+slack.ID, `{"name":"Ops renamed","type":"slack"}`)
	if w.Code != 200 || decode[channelJSON](t, w).Name != "Ops renamed" || !decode[channelJSON](t, w).URLSet {
		t.Fatalf("PUT = %d %s", w.Code, w.Body)
	}
	if opened, err := st.OpenNotificationChannel(context.Background(), channelMasterKey, slack.ID); err != nil || opened.URL != secretURL {
		t.Fatalf("sealed url after PUT = %q, %v", opened.URL, err)
	}
	// PUT with a url replaces it and the host.
	w = alarmReq(h, "PUT", channelsPath+"/"+slack.ID, `{"name":"Ops renamed","type":"slack","url":"https://other.example.org/x/NEWTOKEN"}`)
	if got := decode[channelJSON](t, w); w.Code != 200 || got.URLHost != "other.example.org" || strings.Contains(w.Body.String(), "NEWTOKEN") {
		t.Fatalf("PUT url = %d %s", w.Code, w.Body)
	}

	// PATCH toggles enabled only.
	if w := alarmReq(h, "PATCH", channelsPath+"/"+mail.ID, `{"enabled":false}`); w.Code != 200 || decode[channelJSON](t, w).Enabled {
		t.Fatalf("PATCH disable = %d %s", w.Code, w.Body)
	}
	w = alarmReq(h, "PATCH", channelsPath+"/"+mail.ID, `{"enabled":true}`)
	if got := decode[channelJSON](t, w); w.Code != 200 || !got.Enabled || got.Name != "DBAs" {
		t.Fatalf("PATCH = %d %s", w.Code, w.Body)
	}

	// DELETE.
	if w := alarmReq(h, "DELETE", channelsPath+"/"+mail.ID, ""); w.Code != http.StatusNoContent {
		t.Fatalf("DELETE = %d %s", w.Code, w.Body)
	}
	if w := alarmReq(h, "GET", channelsPath+"/"+mail.ID, ""); w.Code != http.StatusNotFound {
		t.Fatalf("GET deleted = %d", w.Code)
	}
	if strings.Contains(logs.String(), "SECRETTOKEN") || strings.Contains(logs.String(), "NEWTOKEN") {
		t.Fatalf("logs leak the url: %s", logs)
	}
}

func TestNotificationChannelsValidation(t *testing.T) {
	const ok = `https://hooks.example.com/T/B/x`
	for _, tt := range []struct{ name, body string }{
		{"not json", `nope`},
		{"unknown field", `{"name":"x","type":"slack","url":"` + ok + `","bogus":1}`},
		{"empty name", `{"name":" ","type":"slack","url":"` + ok + `"}`},
		{"long name", `{"name":"` + strings.Repeat("n", 101) + `","type":"slack","url":"` + ok + `"}`},
		{"bad type", `{"name":"x","type":"sms","url":"` + ok + `"}`},
		{"email without recipients", `{"name":"x","type":"email"}`},
		{"email bad address", `{"name":"x","type":"email","recipients":["a@x.com","nope"]}`},
		{"email comma inside one element", `{"name":"x","type":"email","recipients":["a@x.com,b@x.com"]}`},
		{"email with url", `{"name":"x","type":"email","recipients":["a@x.com"],"url":"` + ok + `"}`},
		{"slack without url", `{"name":"x","type":"slack"}`},
		{"webhook url not http", `{"name":"x","type":"webhook","url":"ftp://h/x"}`},
		{"teams url without host", `{"name":"x","type":"teams","url":"https://"}`},
		{"slack with recipients", `{"name":"x","type":"slack","url":"` + ok + `","recipients":["a@x.com"]}`},
		{"slack loopback url", `{"name":"x","type":"slack","url":"http://127.0.0.1:8080/hook"}`},
		{"webhook private url", `{"name":"x","type":"webhook","url":"http://10.0.0.1/hook"}`},
		{"slack link-local url", `{"name":"x","type":"slack","url":"http://169.254.169.254/hook"}`},
		{"webhook unspecified url", `{"name":"x","type":"webhook","url":"http://0.0.0.0/hook"}`},
	} {
		t.Run(tt.name, func(t *testing.T) {
			h, st, _ := newChannelHandler(t, nil)
			keep := createChannel(t, h, `{"name":"keep","type":"slack","url":"`+ok+`"}`)
			if w := alarmReq(h, "POST", channelsPath, tt.body); w.Code != http.StatusBadRequest {
				t.Fatalf("POST = %d %s, want 400", w.Code, w.Body)
			}
			if got, _ := st.ListNotificationChannels(context.Background()); len(got) != 1 {
				t.Fatalf("rejected create changed data: %+v", got)
			}
			// The same body as an update must also be rejected and leave the channel as it was.
			before, _ := st.OpenNotificationChannel(context.Background(), channelMasterKey, keep.ID)
			if tt.name == "slack without url" {
				return // valid as an update: it keeps the sealed url
			}
			if w := alarmReq(h, "PUT", channelsPath+"/"+keep.ID, tt.body); w.Code != http.StatusBadRequest {
				t.Fatalf("PUT = %d %s, want 400", w.Code, w.Body)
			}
			after, _ := st.OpenNotificationChannel(context.Background(), channelMasterKey, keep.ID)
			if after.Name != before.Name || after.URL != before.URL || !after.UpdatedAt.Equal(before.UpdatedAt) {
				t.Fatalf("rejected PUT changed the channel: %+v", after)
			}
		})
	}
}

func TestNotificationChannelsErrors(t *testing.T) {
	h, _, _ := newChannelHandler(t, nil)
	a := createChannel(t, h, `{"name":"A","type":"webhook","url":"https://h.example.com/a"}`)
	createChannel(t, h, `{"name":"B","type":"webhook","url":"https://h.example.com/b"}`)
	for _, tt := range []struct {
		name, method, path, body string
		want                     int
	}{
		{"duplicate name on create", "POST", channelsPath, `{"name":"A","type":"slack","url":"https://h.example.com/x"}`, 409},
		{"duplicate name on update", "PUT", channelsPath + "/" + a.ID, `{"name":"B","type":"webhook"}`, 409},
		{"type change without url", "PUT", channelsPath + "/" + a.ID, `{"name":"A","type":"teams"}`, 400},
		{"patch without enabled", "PATCH", channelsPath + "/" + a.ID, `{}`, 400},
		{"get unknown", "GET", channelsPath + "/nope", "", 404},
		{"put unknown", "PUT", channelsPath + "/nope", `{"name":"n","type":"webhook","url":"https://h.example.com/x"}`, 404},
		{"patch unknown", "PATCH", channelsPath + "/nope", `{"enabled":false}`, 404},
		{"delete unknown", "DELETE", channelsPath + "/nope", "", 404},
		{"test unknown", "POST", channelsPath + "/nope/test", "", 404},
		{"collection method", "DELETE", channelsPath, "", 405},
		{"item method", "POST", channelsPath + "/" + a.ID, `{}`, 405},
		{"test method", "GET", channelsPath + "/" + a.ID + "/test", "", 405},
		{"unknown sub path", "POST", channelsPath + "/" + a.ID + "/other", "", 404},
	} {
		t.Run(tt.name, func(t *testing.T) {
			if w := alarmReq(h, tt.method, tt.path, tt.body); w.Code != tt.want {
				t.Fatalf("%s %s = %d %s, want %d", tt.method, tt.path, w.Code, w.Body, tt.want)
			}
		})
	}
	if got := decode[channelJSON](t, alarmReq(h, "GET", channelsPath+"/"+a.ID, "")); got.Name != "A" || got.Type != "webhook" || !got.Enabled {
		t.Fatalf("failed requests changed the channel: %+v", got)
	}
}

func TestNotificationChannelsAccess(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	ch := createChannel(t, h, `{"name":"A","type":"webhook","url":"https://h.example.com/a"}`)
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", time.Now().UTC())
	for _, rq := range []struct{ method, path, body string }{
		{"GET", channelsPath, ""},
		{"POST", channelsPath, `{"name":"v","type":"webhook","url":"https://h.example.com/v"}`},
		{"GET", channelsPath + "/" + ch.ID, ""},
		{"PUT", channelsPath + "/" + ch.ID, `{"name":"v","type":"webhook"}`},
		{"PATCH", channelsPath + "/" + ch.ID, `{"enabled":false}`},
		{"DELETE", channelsPath + "/" + ch.ID, ""},
		{"POST", channelsPath + "/" + ch.ID + "/test", ""},
	} {
		if w := bearerReq(h, rq.method, rq.path, rq.body, viewer); w.Code != http.StatusForbidden {
			t.Errorf("viewer %s %s = %d, want 403", rq.method, rq.path, w.Code)
		}
		if w := bearerReq(h, rq.method, rq.path, rq.body, "wrong"); w.Code != http.StatusUnauthorized {
			t.Errorf("bad token %s %s = %d, want 401", rq.method, rq.path, w.Code)
		}
	}
	if got, _ := st.ListNotificationChannels(context.Background()); len(got) != 1 || got[0].Name != "A" || !got[0].Enabled {
		t.Fatalf("denied requests changed data: %+v", got)
	}
}

type testResult struct {
	Status   string `json:"status"`
	Category string `json:"category"`
	Message  string `json:"message"`
}

func TestNotificationChannelTestEndpoint(t *testing.T) {
	var calls atomic.Int32
	var lastBody atomic.Value
	status := atomic.Int32{}
	status.Store(200)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		b, _ := io.ReadAll(r.Body)
		lastBody.Store(string(b))
		w.WriteHeader(int(status.Load()))
	}))
	defer srv.Close()
	h, st, logs := newChannelHandler(t, nil)
	teams := createChannelStored(t, st, store.NotificationChannel{Name: "T", Type: store.ChannelTeams, URL: srv.URL + "/SECRETTOKEN"})

	// A disabled channel can still be tested; the message goes through the delivery path.
	if w := alarmReq(h, "PATCH", channelsPath+"/"+teams.ID, `{"enabled":false}`); w.Code != 200 {
		t.Fatalf("PATCH = %d", w.Code)
	}
	w := alarmReq(h, "POST", channelsPath+"/"+teams.ID+"/test", "")
	if got := decode[testResult](t, w); w.Code != 200 || got != (testResult{"sent", "ok", "delivered"}) || calls.Load() != 1 {
		t.Fatalf("test = %d %s calls=%d", w.Code, w.Body, calls.Load())
	}
	if body, _ := lastBody.Load().(string); !strings.Contains(body, `"AdaptiveCard"`) || !strings.Contains(body, "T") {
		t.Fatalf("teams payload = %s", body)
	}

	// A failing endpoint is a 200 with a failed result; no URL in the answer or the logs.
	status.Store(404)
	w = alarmReq(h, "POST", channelsPath+"/"+teams.ID+"/test", "")
	got := decode[testResult](t, w)
	if w.Code != 200 || got.Status != "failed" || got.Category != "http_4xx" || strings.Contains(w.Body.String(), "SECRETTOKEN") || calls.Load() != 2 {
		t.Fatalf("failed test = %d %s calls=%d", w.Code, w.Body, calls.Load())
	}
	if strings.Contains(logs.String(), "SECRETTOKEN") {
		t.Fatalf("logs leak the url: %s", logs)
	}
	status.Store(500)
	got = decode[testResult](t, alarmReq(h, "POST", channelsPath+"/"+teams.ID+"/test", ""))
	if got.Status != "failed" || got.Category != "http_5xx" || calls.Load() != 5 {
		t.Fatalf("5xx test = %+v calls=%d (want 3 more attempts)", got, calls.Load())
	}
}

func TestNotificationChannelTestRefusesInternalTargetByDefault(t *testing.T) {
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	st := mustStore(t)
	ch := createChannelStored(t, st, store.NotificationChannel{Name: "T", Type: store.ChannelTeams, URL: srv.URL + "/SECRETTOKEN"})
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	h := withToken(api.NewHandler(st, log, testAdminToken, api.WithSMTPSettings(rules.NewSMTPSettings(rules.SMTPConfig{}), channelMasterKey)))
	w := alarmReq(h, "POST", channelsPath+"/"+ch.ID+"/test", "")
	got := decode[testResult](t, w)
	if w.Code != 200 || got.Status != "failed" || got.Category != "configuration" || !strings.Contains(got.Message, "not allowed") {
		t.Fatalf("test = %d %s, want configuration refusal", w.Code, w.Body)
	}
	if hits.Load() != 0 {
		t.Fatalf("internal endpoint contacted %d times", hits.Load())
	}
	if strings.Contains(w.Body.String(), "SECRETTOKEN") {
		t.Fatalf("response leaks the url: %s", w.Body)
	}
}

func TestNotificationChannelTestEmail(t *testing.T) {
	h, _, _ := newChannelHandler(t, nil)
	mail := createChannel(t, h, `{"name":"M","type":"email","recipients":["a@x.com"]}`)
	if got := decode[testResult](t, alarmReq(h, "POST", channelsPath+"/"+mail.ID+"/test", "")); got.Status != "failed" || got.Category != "configuration" || got.Message != "smtp host is not configured" {
		t.Fatalf("unconfigured smtp = %+v", got)
	}
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	host, ps, _ := net.SplitHostPort(lis.Addr().String())
	_ = lis.Close()
	port, _ := strconv.Atoi(ps)
	h2, _, _ := newChannelHandler(t, rules.NewSMTPSettings(rules.SMTPConfig{Host: host, Port: port, From: "f@x.com", TLS: "none"}))
	mail2 := createChannel(t, h2, `{"name":"M","type":"email","recipients":["a@x.com"]}`)
	if got := decode[testResult](t, alarmReq(h2, "POST", channelsPath+"/"+mail2.ID+"/test", "")); got.Status != "failed" || got.Category != "smtp_connection" {
		t.Fatalf("unreachable smtp = %+v", got)
	}
}
