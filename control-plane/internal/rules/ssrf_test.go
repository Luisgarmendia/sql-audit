package rules

import (
	"context"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestValidateHTTPURLRejectsInternalTargets(t *testing.T) {
	for _, ok := range []string{
		"http://93.184.216.34/hook",
		"https://93.184.216.34:8443/hook?x=1",
		"https://hooks.slack.com/services/T/B/X",
	} {
		if err := ValidateHTTPURL(ok); err != nil {
			t.Errorf("public target %q rejected: %v", ok, err)
		}
	}
	for _, bad := range []string{
		"http://127.0.0.1/hook",
		"http://127.1.2.3/hook",
		"http://10.0.0.1/hook",
		"http://172.16.0.1/hook",
		"http://192.168.1.1/hook",
		"http://[::1]/hook",
		"http://[fc00::1]/hook",
		"http://[fd12:3456::1]/hook",
		"http://169.254.169.254/latest/meta-data",
		"http://[fe80::1]/hook",
		"http://224.0.0.1/hook",
		"http://[ff02::1]/hook",
		"http://0.0.0.0/hook",
		"http://[::]/hook",
		"http://localhost/hook",
		"http://LOCALHOST:8080/hook",
	} {
		err := ValidateHTTPURL(bad)
		if err == nil || !strings.Contains(err.Error(), "not allowed") {
			t.Errorf("internal target %q = %v, want a not-allowed error", bad, err)
		}
	}
}

func TestDefaultHTTPNotifiersRefuseInternalTargets(t *testing.T) {
	for name, nt := range map[string]Notifier{
		"webhook": NewWebhookNotifier(),
		"slack":   NewSlackNotifier(),
		"teams":   NewTeamsNotifier(),
	} {
		t.Run(name, func(t *testing.T) {
			var hits atomic.Int32
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
				hits.Add(1)
				w.WriteHeader(http.StatusOK)
			}))
			defer srv.Close()
			err := nt.Notify(context.Background(), Notification{
				Rule:     store.AlarmRule{Name: "r", NotifyTarget: srv.URL + "/secret-token"},
				GroupKey: "g", OpenedAt: time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC),
			})
			if err == nil || !strings.Contains(err.Error(), "not allowed") {
				t.Fatalf("err = %v, want a not-allowed refusal", err)
			}
			if strings.Contains(err.Error(), "secret-token") {
				t.Fatalf("error leaks the target: %v", err)
			}
			if hits.Load() != 0 {
				t.Fatalf("internal endpoint was contacted %d times", hits.Load())
			}
		})
	}
}

func TestDelivererRefusesInternalTarget(t *testing.T) {
	var hits atomic.Int32
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		hits.Add(1)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	res, err := NewDeliverer(nil).Deliver(context.Background(),
		store.NotificationChannel{ID: "c", Name: "n", Type: store.ChannelWebhook, URL: srv.URL + "/secret-token"},
		testNotification)
	if err == nil || res.Status != ResultFailed || res.Category != "configuration" ||
		!strings.Contains(res.Message, "not allowed") || hits.Load() != 0 {
		t.Fatalf("result = %+v err = %v hits = %d, want configuration refusal", res, err, hits.Load())
	}
	if strings.Contains(res.Message, "secret-token") {
		t.Fatalf("result leaks the target: %+v", res)
	}
}

func TestOutboundHTTPClientsInstallRedirectPolicy(t *testing.T) {
	clients := map[string]*http.Client{
		"webhook":   NewWebhookNotifier().Client,
		"slack":     NewSlackNotifier().Client,
		"teams":     NewTeamsNotifier().Client,
		"deliverer": NewDeliverer(nil).Client,
	}
	for name, c := range clients {
		t.Run(name, func(t *testing.T) {
			if c == nil || c.CheckRedirect == nil {
				t.Fatal("client has no redirect policy")
			}
			for _, raw := range []string{
				"http://127.0.0.1/x", "http://10.0.0.1/x", "http://169.254.169.254/x",
				"http://0.0.0.0/x", "http://224.0.0.1/x", "http://[::1]/x",
			} {
				u, err := url.Parse(raw)
				if err != nil {
					t.Fatal(err)
				}
				req := &http.Request{URL: u, Host: u.Host}
				if err := c.CheckRedirect(req, nil); err == nil || !strings.Contains(err.Error(), "not allowed") {
					t.Errorf("redirect to %s = %v, want not allowed", raw, err)
				}
			}
			u, _ := url.Parse("https://93.184.216.34/hook")
			req := &http.Request{URL: u, Host: u.Host}
			if err := c.CheckRedirect(req, nil); err != nil {
				t.Errorf("public redirect rejected: %v", err)
			}
		})
	}
}
