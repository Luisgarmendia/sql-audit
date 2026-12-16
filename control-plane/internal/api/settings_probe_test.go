package api_test

import (
	"bytes"
	"context"
	"encoding/base64"
	"fmt"
	"log/slog"
	"net/http"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/rules"
)

const probePasswordErr = `{"error":"password required when host, port or user changes"}`

func TestSMTPProbeEndpointChangeWithoutPasswordRejected(t *testing.T) {
	base := `{"host":"smtp.x.com","port":587,"user":"u","password":"old-pw","from":"a@x.com"}`
	for _, tt := range []struct{ name, body string }{
		{"user only", `{"user":"other"}`},
		{"port only", `{"port":2525}`},
		{"padded host", `{"host":"  other.example  "}`},
		{"case changed host", `{"host":"SMTP.X.COM"}`},
		{"host:port", `{"host":"smtp.x.com:587"}`},
		{"whitespace host change", `{"host":"smtp.x.com\t other"}`},
	} {
		t.Run(tt.name, func(t *testing.T) {
			sh := newSMTPHarness(t)
			if code, b := putSMTP(sh.h, base); code != 200 {
				t.Fatalf("seed = %d %s", code, b)
			}
			code, body := putSMTP(sh.h, tt.body)
			if code != http.StatusBadRequest || strings.TrimSpace(body) != probePasswordErr {
				t.Fatalf("PUT = %d %s", code, body)
			}
			got, ok, err := sh.st.LoadSMTP(context.Background(), smtpTestKey)
			if err != nil || !ok || got.Host != "smtp.x.com" || got.Port != 587 || got.User != "u" || got.Password != "old-pw" {
				t.Fatalf("stored changed: %+v ok %v err %v", got, ok, err)
			}
			if live := sh.live.Get(); live.Host != "smtp.x.com" || live.Port != 587 || live.User != "u" || live.Password != "old-pw" {
				t.Fatalf("live changed: %+v", live)
			}
		})
	}
	t.Run("same host padded keeps password", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, base)
		if code, b := putSMTP(sh.h, `{"host":"  smtp.x.com  "}`); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
		if got, _, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey); got.Password != "old-pw" {
			t.Fatalf("password lost: %+v", got)
		}
	})
}

func TestSMTPProbeClearThenHostWithoutPassword(t *testing.T) {
	sh := newSMTPHarness(t)
	putSMTP(sh.h, `{"host":"smtp.x.com","user":"u","password":"old-pw","from":"a@x.com","tls":"tls"}`)
	if code, _ := putSMTP(sh.h, `{"host":"other.example"}`); code != http.StatusBadRequest {
		t.Fatalf("host change = %d", code)
	}
	if code, b := putSMTP(sh.h, `{"host":""}`); code != 200 {
		t.Fatalf("clear = %d %s", code, b)
	}
	if code, b := putSMTP(sh.h, `{"host":"other.example"}`); code != 200 {
		t.Fatalf("host after clear = %d %s", code, b)
	}
	got, ok, err := sh.st.LoadSMTP(context.Background(), smtpTestKey)
	if err != nil || !ok || got.Host != "other.example" || got.Password != "" {
		t.Fatalf("stored = %+v ok %v err %v", got, ok, err)
	}
	if live := sh.live.Get(); live.Password != "" {
		t.Fatalf("live password = %q", live.Password)
	}
}

func TestSMTPProbeRecipientLists(t *testing.T) {
	sh := newSMTPHarness(t)
	f := startFakeSMTP(t, false)
	putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"alerts@x.com","tls":"none"}`, f.host, f.port))
	if w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"a@x.com,b@x.com"}`); w.Code != 200 {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	f.wait(t)
	if _, rcpt := f.snapshot(); len(rcpt) != 2 {
		t.Fatalf("rcpt = %v", rcpt)
	}
	for _, to := range []string{`a@x.com,,b@x.com`, `,a@x.com`, `a@x.com,`, `a@x.com b@x.com`, `a@x.com;b@x.com`} {
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", fmt.Sprintf(`{"to":%q}`, to))
		if w.Code != http.StatusBadRequest {
			t.Errorf("to %q = %d %s", to, w.Code, w.Body)
		}
	}
}

func TestSMTPProbeEmailRuleGate(t *testing.T) {
	sh := newSMTPHarness(t)
	rule := notifyRuleBody("email", "ops@example.com", "")
	if w := alarmReq(sh.h, "POST", "/api/alarm-rules", rule); w.Code != http.StatusBadRequest {
		t.Fatalf("unconfigured = %d", w.Code)
	}
	putSMTP(sh.h, `{"host":"smtp.x.com"}`)
	if w := alarmReq(sh.h, "POST", "/api/alarm-rules", rule); w.Code != http.StatusCreated {
		t.Fatalf("configured = %d %s", w.Code, w.Body)
	}
	putSMTP(sh.h, `{"host":""}`)
	if w := alarmReq(sh.h, "POST", "/api/alarm-rules", rule); w.Code != http.StatusBadRequest {
		t.Fatalf("after clear = %d", w.Code)
	}
}

func TestSMTPLoadErrorBlocksWritesAndTest(t *testing.T) {
	const want503 = `{"error":"smtp settings unavailable; restart controld after fixing the database"}`
	newFailed := func(t *testing.T) smtpHarness {
		sh := newSMTPHarness(t)
		sh.live.MarkLoadFailed()
		return sh
	}
	t.Run("get reports load_error", func(t *testing.T) {
		sh := newFailed(t)
		w := alarmReq(sh.h, "GET", "/api/settings/smtp", "")
		if w.Code != 200 || strings.TrimSpace(w.Body.String()) != `{"host":"","port":587,"user":"","password_set":false,"from":"","tls":"starttls","load_error":true}` {
			t.Fatalf("GET = %d %s", w.Code, w.Body)
		}
	})
	t.Run("get omits load_error normally", func(t *testing.T) {
		sh := newSMTPHarness(t)
		w := alarmReq(sh.h, "GET", "/api/settings/smtp", "")
		if strings.Contains(w.Body.String(), "load_error") {
			t.Fatalf("GET = %s", w.Body)
		}
	})
	t.Run("put without password is refused and stores nothing", func(t *testing.T) {
		sh := newFailed(t)
		for _, body := range []string{`{"host":"new.example"}`, `{"from":"a@x.com"}`, `{}`} {
			if code, b := putSMTP(sh.h, body); code != http.StatusServiceUnavailable || strings.TrimSpace(b) != want503 {
				t.Fatalf("PUT %s = %d %s", body, code, b)
			}
		}
		if _, ok, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey); ok {
			t.Fatal("rows written while load failed")
		}
	})
	t.Run("test is refused", func(t *testing.T) {
		sh := newFailed(t)
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"a@x.com"}`)
		if w.Code != http.StatusServiceUnavailable || strings.TrimSpace(w.Body.String()) != want503 {
			t.Fatalf("test = %d %s", w.Code, w.Body)
		}
	})
	t.Run("explicit clear resets the state", func(t *testing.T) {
		sh := newFailed(t)
		if code, b := putSMTP(sh.h, `{"host":""}`); code != 200 {
			t.Fatalf("clear = %d %s", code, b)
		}
		if sh.live.LoadFailed() {
			t.Fatal("load-failed state not reset")
		}
		if w := alarmReq(sh.h, "GET", "/api/settings/smtp", ""); strings.Contains(w.Body.String(), "load_error") {
			t.Fatalf("GET = %s", w.Body)
		}
		if code, b := putSMTP(sh.h, `{"host":"new.example"}`); code != 200 {
			t.Fatalf("PUT after clear = %d %s", code, b)
		}
	})
}

func TestSMTPTestFailureLogIsRedacted(t *testing.T) {
	const pw = "topsecret-pw"
	leaks := []string{pw, b64(pw), b64("\x00u\x00" + pw)}
	st := mustStore(t)
	live := rules.NewSMTPSettings(rules.SMTPConfig{})
	var logs bytes.Buffer
	h := withToken(api.NewHandler(st, slog.New(slog.NewTextHandler(&logs, nil)), testAdminToken, api.WithSMTPSettings(live, smtpTestKey)))
	host, port := startAuthRejectSMTP(t, strings.Join(leaks, " "))
	if code, b := putSMTP(h, fmt.Sprintf(`{"host":"%s","port":%d,"user":"u","password":"%s","from":"f@x.com","tls":"none"}`, host, port, pw)); code != 200 {
		t.Fatalf("PUT = %d %s", code, b)
	}
	w := alarmReq(h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
	if w.Code != http.StatusBadGateway {
		t.Fatalf("test = %d %s", w.Code, w.Body)
	}
	for _, leak := range leaks {
		if strings.Contains(w.Body.String(), leak) || strings.Contains(logs.String(), leak) {
			t.Fatalf("leak %q in body %s / log %s", leak, w.Body, logs.String())
		}
	}
	if out := logs.String(); !strings.Contains(out, "category=") || !strings.Contains(out, "code=535") || strings.Contains(out, "SERVER-REPLY-TEXT") {
		t.Fatalf("log = %s", out)
	}
}

func b64(s string) string { return base64.StdEncoding.EncodeToString([]byte(s)) }
