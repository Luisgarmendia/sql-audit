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

func TestHealthSettingsDefaultsAndRoundTrip(t *testing.T) {
	h, st := newTestHandler(t)
	w := alarmReq(h, "GET", healthSettingsPath, "")
	if w.Code != 200 || strings.TrimSpace(w.Body.String()) != `{"channel":"none","target":""}` {
		t.Fatalf("GET default = %d %s", w.Code, w.Body)
	}
	for _, tt := range []struct{ body, want string }{
		{`{"channel":"email","target":"ops@x.com, dba@x.com"}`, `{"channel":"email","target":"ops@x.com, dba@x.com"}`},
		{`{"channel":"webhook","target":"https://hooks.example.com/h"}`, `{"channel":"webhook","target":"https://hooks.example.com/h"}`},
		{`{"channel":"slack","target":"http://slack.local/T/B/x"}`, `{"channel":"slack","target":"http://slack.local/T/B/x"}`},
		{`{"channel":"none","target":"ignored@x.com"}`, `{"channel":"none","target":""}`},
	} {
		w := alarmReq(h, "PUT", healthSettingsPath, tt.body)
		if w.Code != 200 || strings.TrimSpace(w.Body.String()) != tt.want {
			t.Fatalf("PUT %s = %d %s, want %s", tt.body, w.Code, w.Body, tt.want)
		}
		if g := alarmReq(h, "GET", healthSettingsPath, ""); strings.TrimSpace(g.Body.String()) != tt.want {
			t.Fatalf("GET after PUT = %s, want %s", g.Body, tt.want)
		}
	}
	if got, err := st.LoadHealthNotify(context.Background()); err != nil || got != (store.HealthNotify{Channel: "none"}) {
		t.Fatalf("stored = %+v, %v", got, err)
	}
	if w := alarmReq(h, "DELETE", healthSettingsPath, ""); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("DELETE = %d", w.Code)
	}
}

func TestHealthSettingsPutValidation(t *testing.T) {
	for _, tt := range []struct{ name, body string }{
		{"bad channel", `{"channel":"sms","target":"x"}`},
		{"missing channel", `{"target":"ops@x.com"}`},
		{"email without target", `{"channel":"email","target":""}`},
		{"bad email", `{"channel":"email","target":"nope"}`},
		{"one bad email in list", `{"channel":"email","target":"a@x.com, b"}`},
		{"webhook not url", `{"channel":"webhook","target":"ftp://x"}`},
		{"webhook without host", `{"channel":"webhook","target":"https://"}`},
		{"slack empty", `{"channel":"slack","target":""}`},
		{"unknown field", `{"channel":"none","bogus":1}`},
		{"not json", `nope`},
	} {
		t.Run(tt.name, func(t *testing.T) {
			h, st := newTestHandler(t)
			seed := store.HealthNotify{Channel: "webhook", Target: "https://keep.example.com/h"}
			if err := st.SaveHealthNotify(context.Background(), seed); err != nil {
				t.Fatal(err)
			}
			if w := alarmReq(h, "PUT", healthSettingsPath, tt.body); w.Code != http.StatusBadRequest {
				t.Fatalf("PUT = %d %s, want 400", w.Code, w.Body)
			}
			if got, _ := st.LoadHealthNotify(context.Background()); got != seed {
				t.Fatalf("rejected input changed settings: %+v", got)
			}
		})
	}
}

func TestHealthSettingsAccess(t *testing.T) {
	h, st := newTestHandler(t)
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", time.Now().UTC())
	if w := bearerReq(h, "PUT", healthSettingsPath, `{"channel":"webhook","target":"https://x.example.com"}`, viewer); w.Code != http.StatusForbidden {
		t.Fatalf("viewer PUT = %d, want 403", w.Code)
	}
	if got, _ := st.LoadHealthNotify(context.Background()); got.Channel != "none" {
		t.Fatalf("viewer changed settings: %+v", got)
	}
	if w := bearerReq(h, "GET", healthSettingsPath, "", "wrong"); w.Code != http.StatusUnauthorized {
		t.Fatalf("bad token = %d, want 401", w.Code)
	}
}
