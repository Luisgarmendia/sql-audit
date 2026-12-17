package auth

import (
	"strings"
	"testing"
	"time"
)

func TestNormalizeUsername(t *testing.T) {
	for in, want := range map[string]string{
		"jdoe":                  "jdoe",
		`CONTOSO\jdoe`:         "jdoe",
		"jdoe@contoso.local":   "jdoe",
		`  CONTOSO\jdoe@x.y  `: "jdoe",
		"":                            "",
		`DOMAIN\`:                     "",
	} {
		if got := NormalizeUsername(in); got != want {
			t.Errorf("NormalizeUsername(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestBuildUserFilterEscapesMetacharacters(t *testing.T) {
	got := BuildUserFilter(DefaultUserFilter, `*)(uid=*))(|(cn=\`)
	want := `(&(objectClass=user)(sAMAccountName=\2a\29\28uid=\2a\29\29\28|\28cn=\5c))`
	if got != want {
		t.Fatalf("filter = %q, want %q", got, want)
	}
	if strings.Count(got, "(") != strings.Count(got, ")") {
		t.Fatalf("filter parentheses unbalanced: %q", got)
	}
}

func TestValidateURL(t *testing.T) {
	for _, tc := range []struct {
		url      string
		startTLS bool
		ok       bool
	}{
		{"ldaps://dc.example.com:636", false, true},
		{"ldaps://dc.example.com", true, true},
		{"ldap://dc.example.com:389", true, true},
		{"ldap://dc.example.com:389", false, false},
		{"http://dc.example.com", true, false},
		{"dc.example.com", true, false},
		{"", false, false},
	} {
		if err := ValidateURL(tc.url, tc.startTLS); (err == nil) != tc.ok {
			t.Errorf("ValidateURL(%q, %v) err = %v, want ok=%v", tc.url, tc.startTLS, err, tc.ok)
		}
	}
}

func TestLDAPRejectsEmptyPasswordBeforeDialing(t *testing.T) {
	// The URL is unreachable and invalid: reaching dial would not return
	// ErrInvalidCredentials.
	_, err := NewLDAP().Authenticate(t.Context(), Config{URL: "ldap://invalid.invalid"}, "alice", "")
	if err != ErrInvalidCredentials {
		t.Fatalf("err = %v, want ErrInvalidCredentials", err)
	}
}

func TestTokens(t *testing.T) {
	a, err := NewToken()
	if err != nil {
		t.Fatal(err)
	}
	b, _ := NewToken()
	if a == b || len(a) != 43 { // 32 bytes, unpadded base64url
		t.Fatalf("tokens must be unique 32-byte values: %q %q", a, b)
	}
	if h := HashToken(a); len(h) != 64 || h == a || h != HashToken(a) {
		t.Fatalf("bad hash %q", h)
	}
}

func TestThrottleLockoutEscalationAndExpiry(t *testing.T) {
	th := NewThrottle()
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)
	for i := 1; i < 5; i++ {
		if locked, _ := th.Fail("k", now); locked {
			t.Fatalf("locked after %d failures", i)
		}
	}
	locked, d := th.Fail("k", now)
	if !locked || d != 5*time.Minute {
		t.Fatalf("5th failure: locked=%v d=%v, want 5m", locked, d)
	}
	if _, l := th.Locked("k", now.Add(4*time.Minute)); !l {
		t.Fatal("expected still locked at 4m")
	}
	now = now.Add(5 * time.Minute)
	if _, l := th.Locked("k", now); l {
		t.Fatal("expected lock to expire at 5m")
	}
	// next lockout doubles, then caps at 30m
	want := []time.Duration{10 * time.Minute, 20 * time.Minute, 30 * time.Minute, 30 * time.Minute}
	for _, w := range want {
		var d time.Duration
		for i := 0; i < 5; i++ {
			_, d = th.Fail("k", now)
		}
		if d != w {
			t.Fatalf("lock = %v, want %v", d, w)
		}
		now = now.Add(d)
	}
}

func TestThrottleForgetsAfterQuietPeriodAndResets(t *testing.T) {
	th := NewThrottle()
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)
	for i := 0; i < 4; i++ {
		th.Fail("k", now)
	}
	now = now.Add(31 * time.Minute)
	if locked, _ := th.Fail("k", now); locked {
		t.Fatal("old failures must be forgotten")
	}
	th.Reset("k")
	for i := 0; i < 4; i++ {
		if locked, _ := th.Fail("k", now); locked {
			t.Fatal("reset must clear the count")
		}
	}
}
