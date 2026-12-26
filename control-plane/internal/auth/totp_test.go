package auth

import (
	"encoding/base32"
	"strings"
	"testing"
	"time"
)

// RFC 6238 TOTP test vectors: the seed is the 20-byte ASCII string
// "12345678901234567890" in base32 without padding.
const rfc6238Secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"

func TestTOTPRFC6238Vectors(t *testing.T) {
	for _, tc := range []struct {
		unix int64
		want string
	}{
		{59, "287082"},
		{1111111109, "081804"},
		{1111111111, "050471"},
		{1234567890, "005924"},
		{2000000000, "279037"},
		{20000000000, "353130"},
	} {
		got, err := TOTPCode(rfc6238Secret, time.Unix(tc.unix, 0).UTC())
		if err != nil {
			t.Fatalf("TOTPCode(%d): %v", tc.unix, err)
		}
		if got != tc.want {
			t.Errorf("TOTPCode(%d) = %q, want %q", tc.unix, got, tc.want)
		}
	}
}

func TestGenerateTOTPSecretFormat(t *testing.T) {
	a, err := GenerateTOTPSecret()
	if err != nil {
		t.Fatal(err)
	}
	b, err := GenerateTOTPSecret()
	if err != nil {
		t.Fatal(err)
	}
	if a == b {
		t.Fatal("two generated secrets are identical")
	}
	if len(a) != 32 || strings.Contains(a, "=") {
		t.Fatalf("secret %q must be 32 un-padded base32 chars", a)
	}
	for _, r := range a {
		if !((r >= 'A' && r <= 'Z') || (r >= '2' && r <= '7')) {
			t.Fatalf("secret %q has non base32 rune %q", a, r)
		}
	}
	raw, err := base32.StdEncoding.WithPadding(base32.NoPadding).DecodeString(a)
	if err != nil || len(raw) != 20 {
		t.Fatalf("secret decodes to %d bytes, err %v; want 20", len(raw), err)
	}
}

func TestVerifyTOTPWindowReplayAndMalformed(t *testing.T) {
	now := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	step := TOTPStep(now)
	codeAt := func(at time.Time) string {
		t.Helper()
		c, err := TOTPCode(rfc6238Secret, at)
		if err != nil {
			t.Fatal(err)
		}
		return c
	}
	current := codeAt(now)
	previous := codeAt(now.Add(-30 * time.Second))
	next := codeAt(now.Add(30 * time.Second))
	for _, tc := range []struct {
		name     string
		code     string
		lastStep int64
		wantStep int64
		wantOK   bool
	}{
		{"current", current, 0, step, true},
		{"previous in window", previous, 0, step - 1, true},
		{"next in window", next, 0, step + 1, true},
		{"too old", codeAt(now.Add(-60 * time.Second)), 0, 0, false},
		{"too new", codeAt(now.Add(60 * time.Second)), 0, 0, false},
		{"replay current", current, step, 0, false},
		{"replay previous", previous, step, 0, false},
		{"after last step current ok", current, step - 1, step, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			gotStep, ok := VerifyTOTP(rfc6238Secret, tc.code, now, tc.lastStep)
			if ok != tc.wantOK || gotStep != tc.wantStep {
				t.Fatalf("VerifyTOTP = (%d, %v), want (%d, %v)", gotStep, ok, tc.wantStep, tc.wantOK)
			}
		})
	}
	wrong := "000000"
	if current == wrong {
		wrong = "000001"
	}
	for _, code := range []string{wrong, "", "12345", "1234567", "abcdef"} {
		if got, ok := VerifyTOTP(rfc6238Secret, code, now, 0); ok || got != 0 {
			t.Errorf("VerifyTOTP(%q) = (%d, %v), want rejected", code, got, ok)
		}
	}
	if _, ok := VerifyTOTP("not valid base32!", current, now, 0); ok {
		t.Error("invalid secret accepted")
	}
	if _, err := TOTPCode("not valid base32!", now); err == nil {
		t.Error("TOTPCode accepted an invalid secret")
	}
	if got := TOTPStep(now); got != now.Unix()/30 {
		t.Fatalf("TOTPStep = %d, want %d", got, now.Unix()/30)
	}
}

func TestRecoveryCodesFormatHashAndMatch(t *testing.T) {
	codes, hashes, err := GenerateRecoveryCodes()
	if err != nil {
		t.Fatal(err)
	}
	if len(codes) != 10 || len(hashes) != 10 {
		t.Fatalf("codes=%d hashes=%d, want 10 each", len(codes), len(hashes))
	}
	seen := map[string]bool{}
	for i, code := range codes {
		if len(code) != 10 {
			t.Errorf("code %q must be 10 chars", code)
		}
		for _, r := range code {
			if !((r >= '0' && r <= '9') || (r >= 'A' && r <= 'F')) {
				t.Errorf("code %q has non uppercase hex rune %q", code, r)
			}
		}
		if seen[code] {
			t.Errorf("duplicate recovery code %q", code)
		}
		seen[code] = true
		hash := hashes[i]
		if len(hash) != 64 || hash == code || strings.ToLower(hash) != hash {
			t.Errorf("hash %q for code %q must be 64 lowercase hex chars", hash, code)
		}
		if got := HashRecoveryCode("  " + strings.ToLower(code) + "  "); got != hash {
			t.Errorf("HashRecoveryCode normalized = %q, want %q", got, hash)
		}
	}
	otherCodes, _, err := GenerateRecoveryCodes()
	if err != nil {
		t.Fatal(err)
	}
	if strings.Join(codes, ",") == strings.Join(otherCodes, ",") {
		t.Fatal("two generated code sets are identical")
	}
	matched, ok := MatchRecoveryHash(hashes, "  "+strings.ToLower(codes[3])+"  ")
	if !ok || matched != hashes[3] {
		t.Fatalf("MatchRecoveryHash = %q, %v; want %q, true", matched, ok, hashes[3])
	}
	if matched, ok := MatchRecoveryHash(hashes, "FFFFFFFFFFFF"); ok || matched != "" {
		t.Fatalf("MatchRecoveryHash unknown = %q, %v; want empty, false", matched, ok)
	}
	if _, ok := MatchRecoveryHash(nil, codes[0]); ok {
		t.Fatal("empty hash list matched a code")
	}
}

func TestOTPAuthURIExact(t *testing.T) {
	const secret = "JBSWY3DPEHPK3PXP"
	for _, tc := range []struct{ account, want string }{
		{"alice", "otpauth://totp/SQL%20Audit:alice?secret=JBSWY3DPEHPK3PXP&issuer=SQL%20Audit&algorithm=SHA1&digits=6&period=30"},
		{"john doe", "otpauth://totp/SQL%20Audit:john%20doe?secret=JBSWY3DPEHPK3PXP&issuer=SQL%20Audit&algorithm=SHA1&digits=6&period=30"},
	} {
		if got := OTPAuthURI("SQL Audit", tc.account, secret); got != tc.want {
			t.Errorf("OTPAuthURI(%q) = %q, want %q", tc.account, got, tc.want)
		}
	}
}

func TestMFAIdentityNormalizes(t *testing.T) {
	for in, want := range map[string]string{
		"alice":     "alice",
		" Alice ":   "alice",
		"ALICE":     "alice",
		"  Bob\t ":  "bob",
		"":          "",
		"   ":       "",
		"Alice@X.Y": "alice@x.y",
	} {
		if got := MFAIdentity(in); got != want {
			t.Errorf("MFAIdentity(%q) = %q, want %q", in, got, want)
		}
	}
}
