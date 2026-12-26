package auth

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/go-ldap/ldap/v3"
)

func TestNormalizeUsername(t *testing.T) {
	for in, want := range map[string]string{
		"jdoe":                 "jdoe",
		`CONTOSO\jdoe`:         "jdoe",
		"jdoe@contoso.local":   "jdoe",
		`  CONTOSO\jdoe@x.y  `: "jdoe",
		"":                     "",
		`DOMAIN\`:              "",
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

func TestAPITokenFormatAndIDs(t *testing.T) {
	a, err := NewAPIToken()
	if err != nil {
		t.Fatal(err)
	}
	b, _ := NewAPIToken()
	if a == b || !strings.HasPrefix(a, APITokenPrefix) || len(a) != len(APITokenPrefix)+43 {
		t.Fatalf("api tokens must be unique prefixed 43-char secrets: %q %q", a, b)
	}
	for _, c := range strings.TrimPrefix(a, APITokenPrefix) {
		if !((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '-' || c == '_') {
			t.Fatalf("api token suffix has non-base64url rune %q in %q", c, a)
		}
	}
	if h := HashToken(a); len(h) != 64 || h == a {
		t.Fatalf("bad api token hash %q", h)
	}
	id, err := NewTokenID()
	if err != nil {
		t.Fatal(err)
	}
	id2, _ := NewTokenID()
	if len(id) != 16 || id == id2 {
		t.Fatalf("token ids must be unique 16-char values: %q %q", id, id2)
	}
	for _, c := range id {
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')) {
			t.Fatalf("token id %q has non lowercase hex rune %q", id, c)
		}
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

func TestThrottleCapEvictsUnlockedOldestFirstAndKeepsLocked(t *testing.T) {
	th := NewThrottle()
	th.maxEntries = 100
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)
	for i := 0; i < 5; i++ {
		th.Fail("locked", now)
	}
	if _, l := th.Locked("locked", now); !l {
		t.Fatal("setup: key must be locked")
	}
	for i := 0; i < 5000; i++ {
		now = now.Add(time.Millisecond)
		th.Fail(fmt.Sprintf("flood-%d", i), now)
		if len(th.entries) > th.maxEntries {
			t.Fatalf("entries = %d, cap %d", len(th.entries), th.maxEntries)
		}
	}
	if _, l := th.Locked("locked", now); !l {
		t.Fatal("locked entry was evicted by the flood")
	}
	if _, ok := th.entries["flood-0"]; ok {
		t.Fatal("oldest unlocked entry should have been evicted")
	}
	if _, ok := th.entries["flood-4999"]; !ok {
		t.Fatal("newest entry should be tracked")
	}
}

func TestThrottleAllLockedRefusesNewKeysWithoutBypass(t *testing.T) {
	th := NewThrottle()
	th.maxEntries = 3
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)
	for _, k := range []string{"a", "b", "c"} {
		for i := 0; i < 5; i++ {
			th.Fail(k, now)
		}
	}
	for i := 0; i < 10; i++ {
		if locked, _ := th.Fail(fmt.Sprintf("new-%d", i), now); locked {
			t.Fatal("untracked key must not report a lockout")
		}
	}
	if len(th.entries) != 3 {
		t.Fatalf("entries = %d, want 3", len(th.entries))
	}
	for _, k := range []string{"a", "b", "c"} {
		if _, l := th.Locked(k, now); !l {
			t.Fatalf("%s lost its lock", k)
		}
	}
}

func TestThrottleWithLimit(t *testing.T) {
	th := NewThrottleWithLimit(ThrottleIPMaxFailures)
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)
	for i := 1; i < 20; i++ {
		if locked, _ := th.Fail("ip", now); locked {
			t.Fatalf("locked after %d failures", i)
		}
	}
	if locked, d := th.Fail("ip", now); !locked || d != 5*time.Minute {
		t.Fatalf("20th failure: locked=%v d=%v", locked, d)
	}
}

type fakeCloser struct{ closed chan struct{} }

func (f fakeCloser) Close() error { close(f.closed); return nil }

func TestWatchContextClosesOnCancelAndStopsCleanly(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	fc := fakeCloser{closed: make(chan struct{})}
	stop := watchContext(ctx, fc)
	cancel()
	select {
	case <-fc.closed:
	case <-time.After(2 * time.Second):
		t.Fatal("connection not closed after cancel")
	}
	stop()

	// stopping before cancel must not close the connection
	ctx2, cancel2 := context.WithCancel(context.Background())
	fc2 := fakeCloser{closed: make(chan struct{})}
	stop2 := watchContext(ctx2, fc2)
	stop2()
	cancel2()
	select {
	case <-fc2.closed:
		t.Fatal("closed after stop")
	case <-time.After(50 * time.Millisecond):
	}
}

func TestSearchErrorMapping(t *testing.T) {
	size := &ldap.Error{ResultCode: ldap.LDAPResultSizeLimitExceeded, Err: errors.New("size limit")}
	if err := searchError(size); !errors.Is(err, ErrInvalidCredentials) {
		t.Fatalf("size limit = %v, want ErrInvalidCredentials", err)
	}
	var amb *AmbiguousUserError
	if err := searchError(size); !errors.Is(err, ErrAmbiguousUser) || !errors.As(err, &amb) {
		t.Fatalf("size limit = %v, want ErrAmbiguousUser", err)
	}
	wrapped := fmt.Errorf("x: %w", size)
	if err := searchError(wrapped); !errors.Is(err, ErrInvalidCredentials) {
		t.Fatalf("wrapped size limit = %v", err)
	}
	down := &ldap.Error{ResultCode: ldap.ErrorNetwork, Err: errors.New("closed")}
	if err := searchError(down); errors.Is(err, ErrInvalidCredentials) || err == nil {
		t.Fatalf("network error = %v, must stay an infrastructure error", err)
	}
}
