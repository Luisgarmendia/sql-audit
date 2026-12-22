package api_test

import (
	"context"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

const healthSettingsPath = "/api/settings/health"

type healthJSON struct {
	ChannelIDs []string `json:"channel_ids"`
}

func TestHealthSettingsDefaultsAndRoundTrip(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	if w := alarmReq(h, "GET", healthSettingsPath, ""); w.Code != 200 || strings.TrimSpace(w.Body.String()) != `{"channel_ids":[]}` {
		t.Fatalf("GET default = %d %s", w.Code, w.Body)
	}
	a := createChannel(t, h, `{"name":"A","type":"webhook","url":"https://h.example.com/a"}`)
	b := createChannel(t, h, `{"name":"B","type":"email","recipients":["ops@x.com"]}`)
	for _, ids := range [][]string{{a.ID, b.ID}, {b.ID}, {}} {
		body := `{"channel_ids":["` + strings.Join(ids, `","`) + `"]}`
		if len(ids) == 0 {
			body = `{"channel_ids":[]}`
		}
		w := alarmReq(h, "PUT", healthSettingsPath, body)
		if got := decode[healthJSON](t, w); w.Code != 200 || strings.Join(got.ChannelIDs, ",") != strings.Join(ids, ",") {
			t.Fatalf("PUT %s = %d %s", body, w.Code, w.Body)
		}
		if got := decode[healthJSON](t, alarmReq(h, "GET", healthSettingsPath, "")); strings.Join(got.ChannelIDs, ",") != strings.Join(ids, ",") {
			t.Fatalf("GET after PUT = %+v, want %v", got, ids)
		}
		if stored, _ := st.LoadHealthChannelIDs(context.Background()); strings.Join(stored, ",") != strings.Join(ids, ",") {
			t.Fatalf("stored = %v, want %v", stored, ids)
		}
	}
	if w := alarmReq(h, "DELETE", healthSettingsPath, ""); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("DELETE = %d", w.Code)
	}
}

func TestHealthSettingsLegacyShapeIsConvertedToChannels(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	ctx := context.Background()
	const url = "https://hooks.example.com/SECRETTOKEN"
	w := alarmReq(h, "PUT", healthSettingsPath, `{"channel":"webhook","target":"`+url+`"}`)
	got := decode[healthJSON](t, w)
	if w.Code != 200 || len(got.ChannelIDs) != 1 || strings.Contains(w.Body.String(), "SECRETTOKEN") {
		t.Fatalf("legacy PUT = %d %s", w.Code, w.Body)
	}
	ch, err := st.OpenNotificationChannel(ctx, channelMasterKey, got.ChannelIDs[0])
	if err != nil || ch.Type != store.ChannelWebhook || ch.URL != url {
		t.Fatalf("converted channel = %+v, %v", ch, err)
	}
	// The same target again reuses the channel (one channel per distinct target).
	w = alarmReq(h, "PUT", healthSettingsPath, `{"channel":"webhook","target":"`+url+`"}`)
	if again := decode[healthJSON](t, w); len(again.ChannelIDs) != 1 || again.ChannelIDs[0] != ch.ID {
		t.Fatalf("second legacy PUT = %s, want the same channel", w.Body)
	}
	if list, _ := st.ListNotificationChannels(ctx); len(list) != 1 {
		t.Fatalf("channels = %d, want 1", len(list))
	}
	// Email lists become one email channel; none clears the setting.
	w = alarmReq(h, "PUT", healthSettingsPath, `{"channel":"email","target":"ops@x.com, dba@x.com"}`)
	mail := decode[healthJSON](t, w)
	if c, _ := st.GetNotificationChannel(ctx, mail.ChannelIDs[0]); w.Code != 200 || c.Type != store.ChannelEmail || len(c.Recipients) != 2 {
		t.Fatalf("legacy email = %d %s %+v", w.Code, w.Body, c)
	}
	if w := alarmReq(h, "PUT", healthSettingsPath, `{"channel":"none","target":"ignored@x.com"}`); w.Code != 200 || strings.TrimSpace(w.Body.String()) != `{"channel_ids":[]}` {
		t.Fatalf("legacy none = %d %s", w.Code, w.Body)
	}
}

func TestHealthSettingsPutValidation(t *testing.T) {
	for _, tt := range []struct{ name, body string }{
		{"unknown channel id", `{"channel_ids":["nope"]}`},
		{"both shapes", `{"channel_ids":[],"channel":"none"}`},
		{"too many ids", `{"channel_ids":[` + strings.Repeat(`"x",`, 50) + `"x"]}`},
		{"bad channel", `{"channel":"sms","target":"x"}`},
		{"missing everything", `{}`},
		{"missing channel", `{"target":"ops@x.com"}`},
		{"email without target", `{"channel":"email","target":""}`},
		{"bad email", `{"channel":"email","target":"nope"}`},
		{"one bad email in list", `{"channel":"email","target":"a@x.com, b"}`},
		{"webhook not url", `{"channel":"webhook","target":"ftp://x"}`},
		{"webhook without host", `{"channel":"webhook","target":"https://"}`},
		{"slack empty", `{"channel":"slack","target":""}`},
		{"unknown field", `{"channel_ids":[],"bogus":1}`},
		{"not json", `nope`},
	} {
		t.Run(tt.name, func(t *testing.T) {
			h, st, _ := newChannelHandler(t, nil)
			keep := createChannel(t, h, `{"name":"keep","type":"webhook","url":"https://keep.example.com/h"}`)
			if err := st.SaveHealthChannelIDs(context.Background(), []string{keep.ID}); err != nil {
				t.Fatal(err)
			}
			if w := alarmReq(h, "PUT", healthSettingsPath, tt.body); w.Code != http.StatusBadRequest {
				t.Fatalf("PUT = %d %s, want 400", w.Code, w.Body)
			}
			if got, _ := st.LoadHealthChannelIDs(context.Background()); len(got) != 1 || got[0] != keep.ID {
				t.Fatalf("rejected input changed settings: %v", got)
			}
			if list, _ := st.ListNotificationChannels(context.Background()); len(list) != 1 {
				t.Fatalf("rejected input created channels: %d", len(list))
			}
		})
	}
}

func TestHealthSettingsAccess(t *testing.T) {
	h, st, _ := newChannelHandler(t, nil)
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", time.Now().UTC())
	for _, method := range []string{"GET", "PUT"} {
		body := ""
		if method == "PUT" {
			body = `{"channel_ids":[]}`
		}
		if w := bearerReq(h, method, healthSettingsPath, body, viewer); w.Code != http.StatusForbidden {
			t.Fatalf("viewer %s = %d, want 403", method, w.Code)
		}
		if w := bearerReq(h, method, healthSettingsPath, body, "wrong"); w.Code != http.StatusUnauthorized {
			t.Fatalf("bad token %s = %d, want 401", method, w.Code)
		}
	}
}
