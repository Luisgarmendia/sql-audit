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
	for _, b := range []string{`{"port":2525}`, `{"password":""}`} {
		if code, body := putSMTP(sh.h, b); code != 200 || !strings.Contains(body, `"password_set":true`) || strings.Contains(body, "s3cr3t-pw") {
			t.Fatalf("PUT %s = %d %s", b, code, body)
		}
	}
	got, ok, err := sh.st.LoadSMTP(context.Background(), smtpTestKey)
	if err != nil || !ok || got.Password != "s3cr3t-pw" || got.Port != 2525 || got.Host != "smtp.x.com" {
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
	if data, _ := f.snapshot(); !strings.Contains(data, "Subject: [SQL Audit] r:") {
		t.Fatalf("data = %s", data)
	}
	putSMTP(sh.h, `{"host":""}`)
	if err := notifier.Notify(context.Background(), n); err == nil {
		t.Fatal("notify after clear succeeded")
	}
}
