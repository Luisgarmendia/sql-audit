package api_test

import (
	"bufio"
	"bytes"
	"context"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

var smtpTestKey = bytes.Repeat([]byte{9}, 32)

type smtpHarness struct {
	h    http.Handler
	st   *store.Store
	live *rules.SMTPSettings
}

func newSMTPHarness(t *testing.T) smtpHarness {
	t.Helper()
	return newSMTPHarnessBase(t)
}

// newSMTPHarnessGuarded builds the handler with the production SMTP target
// guard active (no test seam).
func newSMTPHarnessGuarded(t *testing.T) smtpHarness {
	t.Helper()
	t.Cleanup(api.SetSMTPTargetCheckForTest(nil))
	return newSMTPHarnessBase(t)
}

func newSMTPHarnessBase(t *testing.T) smtpHarness {
	t.Helper()
	st := mustStore(t)
	live := rules.NewSMTPSettings(rules.SMTPConfig{})
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	return smtpHarness{h: withToken(api.NewHandler(st, log, testAdminToken, api.WithSMTPSettings(live, smtpTestKey))), st: st, live: live}
}

type fakeSMTP struct {
	host string
	port int
	mu   sync.Mutex
	data string
	rcpt []string
	conn chan struct{}
}

func (f *fakeSMTP) snapshot() (string, []string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.data, append([]string(nil), f.rcpt...)
}

// startFakeSMTP accepts plain SMTP sessions; reject makes it answer 550 to MAIL FROM.
func startFakeSMTP(t *testing.T, reject bool) *fakeSMTP {
	t.Helper()
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = lis.Close() })
	host, ps, _ := net.SplitHostPort(lis.Addr().String())
	port, _ := strconv.Atoi(ps)
	f := &fakeSMTP{host: host, port: port, conn: make(chan struct{}, 8)}
	go func() {
		for {
			c, err := lis.Accept()
			if err != nil {
				return
			}
			go func() {
				defer c.Close()
				defer func() { f.conn <- struct{}{} }()
				r := bufio.NewReader(c)
				wr := func(s string) { _, _ = fmt.Fprintf(c, "%s\r\n", s) }
				wr("220 fake ready")
				inData := false
				var data strings.Builder
				for {
					line, err := r.ReadString('\n')
					if err != nil {
						return
					}
					l := strings.TrimRight(line, "\r\n")
					if inData {
						if l == "." {
							inData = false
							f.mu.Lock()
							f.data = data.String()
							f.mu.Unlock()
							wr("250 queued")
							continue
						}
						data.WriteString(l + "\n")
						continue
					}
					u := strings.ToUpper(l)
					switch {
					case strings.HasPrefix(u, "MAIL FROM:") && reject:
						wr("550 rejected")
					case strings.HasPrefix(u, "RCPT TO:"):
						f.mu.Lock()
						f.rcpt = append(f.rcpt, l[len("RCPT TO:"):])
						f.mu.Unlock()
						wr("250 OK")
					case u == "DATA":
						inData = true
						wr("354 go")
					case strings.HasPrefix(u, "QUIT"):
						wr("221 bye")
						return
					default:
						wr("250 OK")
					}
				}
			}()
		}
	}()
	return f
}

func (f *fakeSMTP) wait(t *testing.T) {
	t.Helper()
	select {
	case <-f.conn:
	case <-time.After(3 * time.Second):
		t.Fatal("fake smtp session did not finish")
	}
}

func putSMTP(h http.Handler, body string) (int, string) {
	w := alarmReq(h, "PUT", "/api/settings/smtp", body)
	return w.Code, w.Body.String()
}

func TestSMTPSettingsGetDefaults(t *testing.T) {
	sh := newSMTPHarness(t)
	w := alarmReq(sh.h, "GET", "/api/settings/smtp", "")
	want := `{"host":"","port":587,"user":"","password_set":false,"from":"","tls":"starttls"}`
	if w.Code != 200 || strings.TrimSpace(w.Body.String()) != want {
		t.Fatalf("GET = %d %s", w.Code, w.Body)
	}
	if w := alarmReq(sh.h, "DELETE", "/api/settings/smtp", ""); w.Code != http.StatusMethodNotAllowed {
		t.Fatalf("DELETE = %d", w.Code)
	}
}

func TestSMTPSettingsRequireAuthAndHost(t *testing.T) {
	st := mustStore(t)
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)
	for _, path := range []string{"/api/settings/smtp", "/api/settings/smtp/test"} {
		r := httptest.NewRequest("GET", path, nil)
		r.Host = "127.0.0.1:8080"
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != http.StatusUnauthorized {
			t.Fatalf("%s without token = %d", path, w.Code)
		}
	}
	hh, _ := newTestHandler(t)
	r := httptest.NewRequest("GET", "/api/settings/smtp", nil)
	r.Host = "evil.example.com"
	r.Header.Set("Authorization", "Bearer "+testAdminToken)
	w := httptest.NewRecorder()
	hh.ServeHTTP(w, r)
	if w.Code != http.StatusForbidden {
		t.Fatalf("bad host = %d", w.Code)
	}
}

func TestSMTPSettingsPutValidation(t *testing.T) {
	for _, tt := range []struct{ name, body string }{
		{"port zero", `{"host":"h","port":0}`},
		{"port too big", `{"host":"h","port":70000}`},
		{"bad tls", `{"host":"h","tls":"ssl"}`},
		{"unknown field", `{"host":"h","bogus":1}`},
		{"not json", `nope`},
	} {
		t.Run(tt.name, func(t *testing.T) {
			sh := newSMTPHarness(t)
			if code, body := putSMTP(sh.h, tt.body); code != http.StatusBadRequest {
				t.Fatalf("PUT = %d %s, want 400", code, body)
			}
			if sh.live.Configured() {
				t.Fatal("rejected input changed live settings")
			}
			if _, ok, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey); ok {
				t.Fatal("rejected input was stored")
			}
		})
	}
}

func TestSMTPSettingsPasswordEncryptedKeptAndNeverReturned(t *testing.T) {
	sh := newSMTPHarness(t)
	code, body := putSMTP(sh.h, `{"host":"smtp.x.com","port":465,"user":"u","password":"s3cr3t-pw","from":"a@x.com","tls":"tls"}`)
	want := `{"host":"smtp.x.com","port":465,"user":"u","password_set":true,"from":"a@x.com","tls":"tls"}`
	if code != 200 || strings.TrimSpace(body) != want {
		t.Fatalf("PUT = %d %s", code, body)
	}
	// Omitted and empty passwords keep the stored one.
	for _, b := range []string{`{"from":"b@x.com"}`, `{"password":""}`} {
		if code, body := putSMTP(sh.h, b); code != 200 || !strings.Contains(body, `"password_set":true`) || strings.Contains(body, "s3cr3t-pw") {
			t.Fatalf("PUT %s = %d %s", b, code, body)
		}
	}
	got, ok, err := sh.st.LoadSMTP(context.Background(), smtpTestKey)
	if err != nil || !ok || got.Password != "s3cr3t-pw" || got.From != "b@x.com" || got.Host != "smtp.x.com" {
		t.Fatalf("stored = %+v ok %v err %v", got, ok, err)
	}
	if sh.live.Get().Password != "s3cr3t-pw" {
		t.Fatal("live holder lost the password")
	}
	if w := alarmReq(sh.h, "GET", "/api/settings/smtp", ""); strings.Contains(w.Body.String(), "s3cr3t-pw") {
		t.Fatalf("GET leaks password: %s", w.Body)
	}
	// Stored blob must not contain the plaintext.
	snap := filepath.Join(t.TempDir(), "snap.db")
	if err := sh.st.SnapshotTo(snap); err != nil {
		t.Fatal(err)
	}
	dump, err := os.ReadFile(snap)
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(dump, []byte("s3cr3t-pw")) {
		t.Fatal("database file contains the plaintext password")
	}
}

func TestSMTPSettingsClearDisablesEmailRules(t *testing.T) {
	sh := newSMTPHarness(t)
	rule := notifyRuleBody("email", "ops@example.com", "")
	if w := alarmReq(sh.h, "POST", "/api/alarm-rules", rule); w.Code != http.StatusBadRequest {
		t.Fatalf("email rule without smtp = %d", w.Code)
	}
	if code, body := putSMTP(sh.h, `{"host":"smtp.x.com","password":"pw","user":"u"}`); code != 200 {
		t.Fatalf("PUT = %d %s", code, body)
	}
	if w := alarmReq(sh.h, "POST", "/api/alarm-rules", rule); w.Code != http.StatusCreated {
		t.Fatalf("email rule with smtp = %d %s", w.Code, w.Body)
	}
	code, body := putSMTP(sh.h, `{"host":""}`)
	if code != 200 || strings.TrimSpace(body) != `{"host":"","port":587,"user":"","password_set":false,"from":"","tls":"starttls"}` {
		t.Fatalf("clear = %d %s", code, body)
	}
	if w := alarmReq(sh.h, "POST", "/api/alarm-rules", rule); w.Code != http.StatusBadRequest {
		t.Fatalf("email rule after clear = %d", w.Code)
	}
	if _, ok, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey); ok {
		t.Fatal("smtp rows remain after clear")
	}
}

func TestSMTPSettingsTargetPolicy(t *testing.T) {
	for _, host := range []string{
		"127.0.0.1", "10.0.0.5", "172.16.0.5", "192.168.1.5", "::1", "fc00::1", "localhost",
	} {
		t.Run("accept "+host, func(t *testing.T) {
			sh := newSMTPHarnessGuarded(t)
			body := fmt.Sprintf(`{"host":"%s","port":587,"from":"f@x.com","tls":"none"}`, host)
			code, got := putSMTP(sh.h, body)
			if code != http.StatusOK {
				t.Fatalf("PUT = %d %s, want 200", code, got)
			}
			stored, ok, err := sh.st.LoadSMTP(context.Background(), smtpTestKey)
			if err != nil || !ok || stored.Host != host {
				t.Fatalf("stored = %+v ok=%v err=%v", stored, ok, err)
			}
			if live := sh.live.Get(); live.Host != host {
				t.Fatalf("live = %+v, want host %s", live, host)
			}
		})
	}
	for _, host := range []string{"169.254.169.254", "224.0.0.1", "0.0.0.0", "fe80::1", "ff02::1", "::"} {
		t.Run("reject "+host, func(t *testing.T) {
			sh := newSMTPHarnessGuarded(t)
			body := fmt.Sprintf(`{"host":"%s","port":587,"from":"f@x.com","tls":"none"}`, host)
			code, got := putSMTP(sh.h, body)
			if code != http.StatusBadRequest || strings.TrimSpace(got) != `{"error":"host is not an allowed outbound target"}` {
				t.Fatalf("PUT = %d %s, want 400 not allowed", code, got)
			}
			if _, ok, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey); ok {
				t.Fatal("rejected host was stored")
			}
			if live := sh.live.Get(); live.Host != "" {
				t.Fatalf("rejected host reached live settings: %+v", live)
			}
		})
	}
}

func TestSMTPTestEndpointServiceTargetPolicy(t *testing.T) {
	t.Run("loopback accepted", func(t *testing.T) {
		t.Cleanup(api.SetSMTPTargetCheckForTest(nil))
		f := startFakeSMTP(t, false)
		st := mustStore(t)
		live := rules.NewSMTPSettings(rules.SMTPConfig{Host: f.host, Port: f.port, From: "f@x.com", TLS: "none"})
		log := slog.New(slog.NewTextHandler(io.Discard, nil))
		h := withToken(api.NewHandler(st, log, testAdminToken, api.WithSMTPSettings(live, smtpTestKey)))
		w := alarmReq(h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
		if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"ok":true}` {
			t.Fatalf("test = %d %s, want 200 ok", w.Code, w.Body)
		}
		f.wait(t)
	})
	t.Run("link-local rejected", func(t *testing.T) {
		t.Cleanup(api.SetSMTPTargetCheckForTest(nil))
		st := mustStore(t)
		live := rules.NewSMTPSettings(rules.SMTPConfig{Host: "169.254.169.254", Port: 587, From: "f@x.com", TLS: "none"})
		log := slog.New(slog.NewTextHandler(io.Discard, nil))
		h := withToken(api.NewHandler(st, log, testAdminToken, api.WithSMTPSettings(live, smtpTestKey)))
		w := alarmReq(h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
		if w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"SMTP host is not an allowed outbound target"}` {
			t.Fatalf("test = %d %s, want 400 not allowed", w.Code, w.Body)
		}
	})
}

func TestSMTPTestEndpoint(t *testing.T) {
	t.Run("not configured", func(t *testing.T) {
		sh := newSMTPHarness(t)
		if w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`); w.Code != http.StatusBadRequest {
			t.Fatalf("status = %d", w.Code)
		}
	})
	t.Run("success with explicit to", func(t *testing.T) {
		sh := newSMTPHarness(t)
		f := startFakeSMTP(t, false)
		body := fmt.Sprintf(`{"host":"%s","port":%d,"from":"alerts@x.com","tls":"none"}`, f.host, f.port)
		if code, b := putSMTP(sh.h, body); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
		if w.Code != 200 || strings.TrimSpace(w.Body.String()) != `{"ok":true}` {
			t.Fatalf("test = %d %s", w.Code, w.Body)
		}
		f.wait(t)
		data, rcpt := f.snapshot()
		if len(rcpt) != 1 || !strings.Contains(rcpt[0], "<ops@x.com>") {
			t.Fatalf("rcpt = %v", rcpt)
		}
		if !strings.Contains(data, "Subject: [SQL Audit] Correo de prueba") {
			t.Fatalf("data = %s", data)
		}
	})
	t.Run("falls back to from then user", func(t *testing.T) {
		sh := newSMTPHarness(t)
		f := startFakeSMTP(t, false)
		putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"f@x.com","tls":"none"}`, f.host, f.port))
		if w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", ""); w.Code != 200 {
			t.Fatalf("test = %d %s", w.Code, w.Body)
		}
		f.wait(t)
		if _, rcpt := f.snapshot(); len(rcpt) != 1 || !strings.Contains(rcpt[0], "<f@x.com>") {
			t.Fatalf("rcpt = %v", rcpt)
		}
	})
	t.Run("no recipient", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, `{"host":"127.0.0.1","port":1,"tls":"none"}`)
		if w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{}`); w.Code != http.StatusBadRequest {
			t.Fatalf("status = %d %s", w.Code, w.Body)
		}
	})
	t.Run("send failure is 502 without password", func(t *testing.T) {
		sh := newSMTPHarness(t)
		f := startFakeSMTP(t, true)
		putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"f@x.com","tls":"none","password":"topsecret-pw"}`, f.host, f.port))
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
		if w.Code != http.StatusBadGateway || !strings.Contains(w.Body.String(), `"error"`) || strings.Contains(w.Body.String(), "topsecret-pw") {
			t.Fatalf("test = %d %s", w.Code, w.Body)
		}
	})
	t.Run("method", func(t *testing.T) {
		sh := newSMTPHarness(t)
		if w := alarmReq(sh.h, "GET", "/api/settings/smtp/test", ""); w.Code != http.StatusMethodNotAllowed {
			t.Fatalf("status = %d", w.Code)
		}
	})
}

func TestSMTPHotApplyToEmailNotifier(t *testing.T) {
	sh := newSMTPHarness(t)
	notifier := rules.NewLiveEmailNotifier(sh.live)
	n := rules.Notification{
		Rule:     store.AlarmRule{Name: "r", NotifyChannel: "email", NotifyTarget: "ops@x.com"},
		GroupKey: "{}", EventCount: 3, OpenedAt: time.Now(),
	}
	if err := notifier.Notify(context.Background(), n); err == nil {
		t.Fatal("notify before configuration succeeded")
	}
	f := startFakeSMTP(t, false)
	if code, b := putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"alerts@x.com","tls":"none"}`, f.host, f.port)); code != 200 {
		t.Fatalf("PUT = %d %s", code, b)
	}
	if err := notifier.Notify(context.Background(), n); err != nil {
		t.Fatalf("notify after PUT: %v", err)
	}
	f.wait(t)
	if data, _ := f.snapshot(); !strings.Contains(data, "Subject: [SQL Audit] CRÍTICO · r · {}") {
		t.Fatalf("data = %s", data)
	}
	putSMTP(sh.h, `{"host":""}`)
	if err := notifier.Notify(context.Background(), n); err == nil {
		t.Fatal("notify after clear succeeded")
	}
}

func TestSMTPSettingsPasswordRequiredWhenEndpointChanges(t *testing.T) {
	const wantErr = `{"error":"password required when host, port or user changes"}`
	base := `{"host":"smtp.x.com","port":587,"user":"u","password":"old-pw","from":"a@x.com"}`
	for _, tt := range []struct{ name, body string }{
		{"host", `{"host":"evil.example"}`},
		{"host padded", `{"host":"  evil.example  "}`},
		{"port", `{"port":2525}`},
		{"user", `{"user":"other"}`},
		{"empty password", `{"host":"evil.example","password":""}`},
	} {
		t.Run(tt.name, func(t *testing.T) {
			sh := newSMTPHarness(t)
			if code, b := putSMTP(sh.h, base); code != 200 {
				t.Fatalf("seed PUT = %d %s", code, b)
			}
			code, body := putSMTP(sh.h, tt.body)
			if code != http.StatusBadRequest || strings.TrimSpace(body) != wantErr {
				t.Fatalf("PUT = %d %s", code, body)
			}
			got, ok, err := sh.st.LoadSMTP(context.Background(), smtpTestKey)
			if err != nil || !ok || got.Host != "smtp.x.com" || got.Port != 587 || got.User != "u" || got.Password != "old-pw" {
				t.Fatalf("stored changed: %+v ok %v err %v", got, ok, err)
			}
			if live := sh.live.Get(); live.Host != "smtp.x.com" || live.Password != "old-pw" {
				t.Fatalf("live changed: %+v", live)
			}
		})
	}
	t.Run("new password allows change", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, base)
		if code, b := putSMTP(sh.h, `{"host":"new.example","password":"new-pw"}`); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
		got, _, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey)
		if got.Host != "new.example" || got.Password != "new-pw" {
			t.Fatalf("stored = %+v", got)
		}
	})
	t.Run("from and tls keep password", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, base)
		if code, b := putSMTP(sh.h, `{"from":"b@x.com","tls":"none"}`); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
		got, _, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey)
		if got.From != "b@x.com" || got.TLS != "none" || got.Password != "old-pw" {
			t.Fatalf("stored = %+v", got)
		}
	})
	t.Run("same endpoint resent keeps password", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, base)
		if code, b := putSMTP(sh.h, `{"host":" smtp.x.com ","port":587,"user":"u"}`); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
	})
	t.Run("clear without password", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, base)
		if code, b := putSMTP(sh.h, `{"host":""}`); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
	})
	t.Run("no stored password allows change", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, `{"host":"smtp.x.com"}`)
		if code, b := putSMTP(sh.h, `{"host":"other.example"}`); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
	})
}

func TestSMTPSettingsPutEdgeCases(t *testing.T) {
	t.Run("blank host rejected", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, `{"host":"smtp.x.com"}`)
		code, body := putSMTP(sh.h, `{"host":"   "}`)
		if code != http.StatusBadRequest || strings.TrimSpace(body) != `{"error":"host must not be blank"}` {
			t.Fatalf("PUT = %d %s", code, body)
		}
		if got, ok, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey); !ok || got.Host != "smtp.x.com" {
			t.Fatalf("settings changed: %+v ok %v", got, ok)
		}
	})
	t.Run("empty object is a no-op", func(t *testing.T) {
		sh := newSMTPHarness(t)
		putSMTP(sh.h, `{"host":"smtp.x.com","port":2525,"user":"u","password":"pw","tls":"none"}`)
		code, body := putSMTP(sh.h, `{}`)
		want := `{"host":"smtp.x.com","port":2525,"user":"u","password_set":true,"from":"","tls":"none"}`
		if code != 200 || strings.TrimSpace(body) != want {
			t.Fatalf("PUT {} = %d %s", code, body)
		}
		if got, _, _ := sh.st.LoadSMTP(context.Background(), smtpTestKey); got.Password != "pw" || got.Port != 2525 {
			t.Fatalf("stored changed: %+v", got)
		}
	})
	t.Run("empty object when unconfigured", func(t *testing.T) {
		sh := newSMTPHarness(t)
		if code, body := putSMTP(sh.h, `{}`); code != 200 || !strings.Contains(body, `"host":""`) {
			t.Fatalf("PUT {} = %d %s", code, body)
		}
	})
}

func TestSMTPTestRecipientList(t *testing.T) {
	sh := newSMTPHarness(t)
	f := startFakeSMTP(t, false)
	putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"alerts@x.com","tls":"none"}`, f.host, f.port))
	w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"a@x.com, b@x.com"}`)
	if w.Code != 200 {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	f.wait(t)
	if _, rcpt := f.snapshot(); len(rcpt) != 2 {
		t.Fatalf("rcpt = %v", rcpt)
	}
	for _, to := range []string{`a@x.com,`, `a@x.com,bad`, `bad`} {
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", fmt.Sprintf(`{"to":%q}`, to))
		if w.Code != http.StatusBadRequest || strings.TrimSpace(w.Body.String()) != `{"error":"to must be a comma-separated list of valid email addresses"}` {
			t.Fatalf("to %q = %d %s", to, w.Code, w.Body)
		}
	}
}

// startAuthRejectSMTP answers AUTH with a reply that echoes leak.
func startAuthRejectSMTP(t *testing.T, leak string) (string, int) {
	t.Helper()
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = lis.Close() })
	host, ps, _ := net.SplitHostPort(lis.Addr().String())
	port, _ := strconv.Atoi(ps)
	go func() {
		for {
			c, err := lis.Accept()
			if err != nil {
				return
			}
			go func() {
				defer c.Close()
				r := bufio.NewReader(c)
				_, _ = fmt.Fprintf(c, "220 ready\r\n")
				for {
					line, err := r.ReadString('\n')
					if err != nil {
						return
					}
					u := strings.ToUpper(strings.TrimSpace(line))
					switch {
					case strings.HasPrefix(u, "EHLO"):
						_, _ = fmt.Fprintf(c, "250-fake\r\n250 AUTH PLAIN\r\n")
					case strings.HasPrefix(u, "AUTH"):
						_, _ = fmt.Fprintf(c, "535 bad credentials %s SERVER-REPLY-TEXT\r\n", leak)
					case strings.HasPrefix(u, "QUIT"):
						_, _ = fmt.Fprintf(c, "221 bye\r\n")
						return
					default:
						_, _ = fmt.Fprintf(c, "250 OK\r\n")
					}
				}
			}()
		}
	}()
	return host, port
}

func TestSMTPTestFailureIsSanitized(t *testing.T) {
	const pw = "topsecret-pw"
	t.Run("auth", func(t *testing.T) {
		sh := newSMTPHarness(t)
		host, port := startAuthRejectSMTP(t, pw)
		if code, b := putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%d,"user":"u","password":"%s","from":"f@x.com","tls":"none"}`, host, port, pw)); code != 200 {
			t.Fatalf("PUT = %d %s", code, b)
		}
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
		body := w.Body.String()
		if w.Code != http.StatusBadGateway || strings.TrimSpace(body) != `{"error":"SMTP test failed: authentication failed"}` {
			t.Fatalf("test = %d %s", w.Code, body)
		}
		if strings.Contains(body, pw) || strings.Contains(body, "SERVER-REPLY-TEXT") {
			t.Fatalf("body leaks: %s", body)
		}
	})
	t.Run("rejected sender", func(t *testing.T) {
		sh := newSMTPHarness(t)
		f := startFakeSMTP(t, true)
		putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%d,"from":"f@x.com","tls":"none"}`, f.host, f.port))
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
		if w.Code != http.StatusBadGateway || strings.TrimSpace(w.Body.String()) != `{"error":"SMTP test failed: sender or recipient rejected"}` {
			t.Fatalf("test = %d %s", w.Code, w.Body)
		}
	})
	t.Run("connection", func(t *testing.T) {
		sh := newSMTPHarness(t)
		lis, _ := net.Listen("tcp", "127.0.0.1:0")
		host, ps, _ := net.SplitHostPort(lis.Addr().String())
		_ = lis.Close()
		putSMTP(sh.h, fmt.Sprintf(`{"host":"%s","port":%s,"from":"f@x.com","tls":"none"}`, host, ps))
		w := alarmReq(sh.h, "POST", "/api/settings/smtp/test", `{"to":"ops@x.com"}`)
		if w.Code != http.StatusBadGateway || strings.TrimSpace(w.Body.String()) != `{"error":"SMTP test failed: connection failed"}` {
			t.Fatalf("test = %d %s", w.Code, w.Body)
		}
	})
}
