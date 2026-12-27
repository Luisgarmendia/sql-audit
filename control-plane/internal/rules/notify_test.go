package rules

import (
	"context"
	"errors"
	"net"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/netguard"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestValidateEmailTargets(t *testing.T) {
	for _, ok := range []string{"a@x.com", "a@x.com, b@x.com"} {
		if err := ValidateEmailTargets(ok); err != nil {
			t.Errorf("%q: %v", ok, err)
		}
	}
	for _, bad := range []string{"", "a@x.com,", "a@x.com,bad", "bad"} {
		if err := ValidateEmailTargets(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

func TestSendTestEmailConnectionFailureCategory(t *testing.T) {
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	host, ps, _ := net.SplitHostPort(lis.Addr().String())
	_ = lis.Close()
	port, _ := strconv.Atoi(ps)
	err = SendTestEmail(context.Background(), SMTPConfig{Host: host, Port: port, From: "f@x.com", TLS: "none"}, "a@x.com")
	var sf *SMTPFailure
	if !errors.As(err, &sf) || sf.Category != "connection failed" {
		t.Fatalf("err = %v", err)
	}
}

func TestSendTestEmailServiceGuardRejectsBlockedTargets(t *testing.T) {
	for _, host := range []string{"169.254.169.254", "fe80::1", "224.0.0.1", "0.0.0.0", "::"} {
		t.Run(host, func(t *testing.T) {
			err := SendTestEmail(context.Background(), SMTPConfig{Host: host, Port: 587, From: "f@x.com", TLS: "none"}, "a@x.com")
			if !errors.Is(err, netguard.ErrForbiddenAddress) {
				t.Fatalf("err = %v, want ErrForbiddenAddress", err)
			}
			var sf *SMTPFailure
			if !errors.As(err, &sf) || sf.Category != "connection failed" {
				t.Fatalf("err = %v, want connection failed SMTPFailure", err)
			}
		})
	}
}

func TestCustomNotificationMessage(t *testing.T) {
	n := Notification{
		Rule:        store.AlarmRule{Name: "audit_health", NotifyTarget: "ops@x.com"},
		Subject:     "inst-1 critical",
		Lines:       []string{"Instance: inst-1", "Estado: critical", "- audit disabled <b>"},
		IncidentURL: "https://c.example.com/?view=agents",
	}
	if got := emailSubject(n); got != "[SQL Audit] CRÍTICO · inst-1" {
		t.Errorf("subject = %q", got)
	}
	if got, want := slackSummary(n), "[SQL Audit] inst-1 critical\nInstance: inst-1\nEstado: critical\n- audit disabled <b>\nhttps://c.example.com/?view=agents"; got != want {
		t.Errorf("slack = %q, want %q", got, want)
	}
	mail := string(buildEmailMessage("a@x.com", []string{"ops@x.com"}, n))
	for _, want := range []string{
		"Content-Type: multipart/alternative; boundary=",
		"Content-Type: text/plain; charset=utf-8",
		"Content-Type: text/html; charset=utf-8",
		"Subject: [SQL Audit] CRÍTICO · inst-1\r\n",
		"\r\nInstance: inst-1\r\nEstado: critical\r\n- audit disabled <b>\r\n",
		"Link: https://c.example.com/?view=agents\r\n",
		"Salud de la auditoría · inst-1",
		"audit disabled &lt;b&gt;",
		`href="https://c.example.com/?view=agents"`,
		"Abrir en la consola",
	} {
		if !strings.Contains(mail, want) {
			t.Errorf("email lacks %q: %q", want, mail)
		}
	}
	if !strings.Contains(mail, "audit disabled &lt;b&gt;") {
		t.Errorf("html part did not escape the reason: %q", mail)
	}
	htmlPart := mail[strings.Index(mail, "Content-Type: text/html"):]
	if strings.Contains(htmlPart, "audit disabled <b>") || strings.Contains(mail, "Rule:") || strings.Contains(mail, "Events:") {
		t.Errorf("email kept unescaped or incident-only content: %q", mail)
	}
}

func TestEmailSubjectFormats(t *testing.T) {
	for _, tt := range []struct {
		name string
		n    Notification
		want string
	}{
		{"incident keeps the id suffix", Notification{Rule: store.AlarmRule{Name: "failed logins"}, GroupKey: `{"principal":"alice"}`, IncidentID: "inc-1"}, `[SQL Audit] CRÍTICO · failed logins · {"principal":"alice"} #inc-1`},
		{"incident without id", Notification{Rule: store.AlarmRule{Name: "r"}}, "[SQL Audit] CRÍTICO · r"},
		{"health recovered", Notification{Subject: "Salud de la auditoría de inst-1: recuperada (OK)", GroupKey: "inst-1", Lines: []string{"Estado: ok (recuperada)"}}, "[SQL Audit] RECUPERADO · inst-1"},
		{"health warning", Notification{Subject: "Salud de la auditoría de inst-1: WARNING", GroupKey: "inst-1", Lines: []string{"Estado: warning"}}, "[SQL Audit] ADVERTENCIA · inst-1"},
		{"health critical", Notification{Subject: "Salud de la auditoría de inst-1: CRITICAL", GroupKey: "inst-1", Lines: []string{"Estado: critical"}}, "[SQL Audit] CRÍTICO · inst-1"},
		{"generic custom message", Notification{Subject: "Test notification"}, "[SQL Audit] Test notification"},
	} {
		t.Run(tt.name, func(t *testing.T) {
			if got := emailSubject(tt.n); got != tt.want {
				t.Fatalf("subject = %q, want %q", got, tt.want)
			}
		})
	}
}

func TestEmailHeaderInjectionIsBlocked(t *testing.T) {
	n := Notification{
		Rule:    store.AlarmRule{Name: "r"},
		Subject: "hola\r\nBcc: evil@example.com",
		Lines:   []string{"x"},
	}
	mail := string(buildEmailMessage("a@x.com\r\nBcc: evil@example.com", []string{"ops@x.com\r\nBcc: evil@example.com"}, n))
	head, _, ok := strings.Cut(mail, "\r\n\r\n")
	if !ok {
		t.Fatalf("no header/body separator: %q", mail)
	}
	for _, line := range strings.Split(head, "\r\n") {
		if strings.HasPrefix(line, "Bcc:") {
			t.Fatalf("injected header: %q", line)
		}
	}
	if !strings.Contains(head, "Subject: [SQL Audit] hola  Bcc: evil@example.com") {
		t.Errorf("subject not sanitized: %q", head)
	}
}

func TestRenderEmailHTML(t *testing.T) {
	t.Run("incident facts, escaping and button", func(t *testing.T) {
		n := Notification{
			Rule:        store.AlarmRule{Name: "failed <logins>", Threshold: 5, WindowSeconds: 300},
			GroupKey:    `{"principal":"alice <script>alert(1)</script>","instance_id":"inst-1"}`,
			EventCount:  7,
			OpenedAt:    time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC),
			IncidentID:  "inc-1",
			IncidentURL: "https://c.example.com/?incident=inc-1&view=alarms",
		}
		html := renderEmailHTML(n)
		for _, want := range []string{
			"failed &lt;logins&gt;", "inst-1", "alice &lt;script&gt;", "≥ 5 eventos / ventana 300s",
			"#b42318", "CRÍTICO", "Eventos", "Abierto", "inc-1", "max-width:600px",
			`href="https://c.example.com/?incident=inc-1&amp;view=alarms"`, "Abrir en la consola",
		} {
			if !strings.Contains(html, want) {
				t.Errorf("html lacks %q:\n%s", want, html)
			}
		}
		if strings.Contains(html, "<script>") {
			t.Fatalf("unescaped script in html:\n%s", html)
		}
	})
	t.Run("no public url means no button", func(t *testing.T) {
		html := renderEmailHTML(Notification{Rule: store.AlarmRule{Name: "r"}, GroupKey: "g", OpenedAt: time.Now()})
		if strings.Contains(html, "Abrir en la consola") || strings.Contains(html, "href=") {
			t.Fatalf("html has a link without a url:\n%s", html)
		}
	})
	t.Run("health warning lists reasons with the amber badge", func(t *testing.T) {
		n := Notification{
			Rule:     store.AlarmRule{Name: "audit_health"},
			GroupKey: "inst-1",
			Subject:  "Salud de la auditoría de inst-1: WARNING",
			Lines:    []string{"Instancia: inst-1", "Estado: warning", "- audit disabled <x>"},
			OpenedAt: time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC),
		}
		html := renderEmailHTML(n)
		for _, want := range []string{"#b54708", "ADVERTENCIA", "Salud de la auditoría · inst-1", "Motivos", "audit disabled &lt;x&gt;", "<li"} {
			if !strings.Contains(html, want) {
				t.Errorf("html lacks %q:\n%s", want, html)
			}
		}
	})
	t.Run("recovered is green and info is blue", func(t *testing.T) {
		recovered := renderEmailHTML(Notification{Subject: "Salud de la auditoría de inst-1: recuperada (OK)", GroupKey: "inst-1", Lines: []string{"Estado: ok (recuperada)"}})
		if !strings.Contains(recovered, "#067647") || !strings.Contains(recovered, "RECUPERADO") {
			t.Errorf("recovered html = %s", recovered)
		}
		info := renderEmailHTML(Notification{Subject: "Test notification", Lines: []string{"Channel: ops"}})
		if !strings.Contains(info, "#175cd3") || !strings.Contains(info, "INFO") || !strings.Contains(info, "Channel: ops") {
			t.Errorf("info html = %s", info)
		}
	})
}

func TestValidateHTTPURL(t *testing.T) {
	for _, ok := range []string{"http://h/x", "https://h.example.com:8443/a?b=c"} {
		if err := ValidateHTTPURL(ok); err != nil {
			t.Errorf("%q: %v", ok, err)
		}
	}
	for _, bad := range []string{"", "ftp://h", "https://", "h.example.com", "http://%zz"} {
		if err := ValidateHTTPURL(bad); err == nil {
			t.Errorf("%q accepted", bad)
		}
	}
}

type failingTransport struct{ err error }

func (f failingTransport) RoundTrip(*http.Request) (*http.Response, error) { return nil, f.err }

func TestDeliveryErrorsDoNotLeakTarget(t *testing.T) {
	const secret = "https://hooks.slack.com/services/SECRET"
	client := &http.Client{Transport: failingTransport{err: errors.New("connection refused")}}
	n := Notification{Rule: store.AlarmRule{Name: "r", NotifyTarget: secret}, GroupKey: "g"}
	for name, nt := range map[string]Notifier{
		"webhook": &WebhookNotifier{Client: client, Backoff: []time.Duration{0}},
		"slack":   &SlackNotifier{Client: client},
	} {
		err := nt.Notify(context.Background(), n)
		if err == nil {
			t.Fatalf("%s: expected an error", name)
		}
		if strings.Contains(err.Error(), "SECRET") || strings.Contains(err.Error(), "hooks.slack.com") {
			t.Errorf("%s: error leaks the target: %v", name, err)
		}
		if !strings.Contains(err.Error(), "connection refused") {
			t.Errorf("%s: error lost its cause: %v", name, err)
		}
	}
}

func TestUppercaseSchemeIsAcceptedAndDelivered(t *testing.T) {
	var got int
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { got++ }))
	defer srv.Close()
	if err := ValidateHTTPURL("HTTP://93.184.216.34/x"); err != nil {
		t.Fatalf("validate public uppercase scheme: %v", err)
	}
	target := "HTTP" + strings.TrimPrefix(srv.URL, "http") + "/x"
	n := Notification{Rule: store.AlarmRule{Name: "r", NotifyTarget: target}, GroupKey: "g"}
	webhook, slack := NewWebhookNotifier(), NewSlackNotifier()
	webhook.Client, slack.Client = loopbackHTTPClient(), loopbackHTTPClient()
	for name, nt := range map[string]Notifier{"webhook": webhook, "slack": slack} {
		if err := nt.Notify(context.Background(), n); err != nil {
			t.Errorf("%s: %v", name, err)
		}
	}
	if got != 2 {
		t.Fatalf("delivered %d requests, want 2", got)
	}
}
