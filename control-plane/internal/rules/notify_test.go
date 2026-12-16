package rules

import (
	"context"
	"errors"
	"net"
	"strconv"
	"testing"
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
