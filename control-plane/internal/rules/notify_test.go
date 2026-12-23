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

func TestCustomNotificationMessage(t *testing.T) {
	n := Notification{
		Rule:        store.AlarmRule{Name: "audit_health", NotifyTarget: "ops@x.com"},
		Subject:     "inst-1 critical",
		Lines:       []string{"Instance: inst-1", "- audit disabled"},
		IncidentURL: "https://c.example.com/?view=agents",
	}
	if got := notificationSubject(n); got != "[SQL Audit] inst-1 critical" {
		t.Errorf("subject = %q", got)
	}
	if got, want := slackSummary(n), "[SQL Audit] inst-1 critical\nInstance: inst-1\n- audit disabled\nhttps://c.example.com/?view=agents"; got != want {
		t.Errorf("slack = %q, want %q", got, want)
	}
	mail := string(buildEmailMessage("a@x.com", []string{"ops@x.com"}, n))
	for _, want := range []string{"Subject: [SQL Audit] inst-1 critical\r\n", "\r\nInstance: inst-1\r\n- audit disabled\r\n", "Link: https://c.example.com/?view=agents\r\n"} {
		if !strings.Contains(mail, want) {
			t.Errorf("email lacks %q: %q", want, mail)
		}
	}
	if strings.Contains(mail, "Rule:") || strings.Contains(mail, "Events:") {
		t.Errorf("email kept the incident layout: %q", mail)
	}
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
	target := "HTTP" + strings.TrimPrefix(srv.URL, "http") + "/x"
	if err := ValidateHTTPURL(target); err != nil {
		t.Fatalf("validate: %v", err)
	}
	n := Notification{Rule: store.AlarmRule{Name: "r", NotifyTarget: target}, GroupKey: "g"}
	for name, nt := range map[string]Notifier{"webhook": NewWebhookNotifier(), "slack": NewSlackNotifier()} {
		if err := nt.Notify(context.Background(), n); err != nil {
			t.Errorf("%s: %v", name, err)
		}
	}
	if got != 2 {
		t.Fatalf("delivered %d requests, want 2", got)
	}
}
