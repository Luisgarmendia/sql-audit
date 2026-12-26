package auth

import (
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha1"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base32"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"net/url"
	"strings"
	"time"
)

// TOTP parameters shared by enrollment, confirmation and login verification.
const (
	TOTPDigits = 6
	TOTPPeriod = 30 * time.Second

	totpSecretBytes = 20
	recoveryCodeLen = 5
	recoveryCount   = 10
)

// MFAIdentity is the normalized directory username used as the MFA enrollment
// key: trimmed and lowercased.
func MFAIdentity(username string) string {
	return strings.ToLower(strings.TrimSpace(username))
}

// GenerateTOTPSecret returns a fresh 20-byte secret encoded as uppercase
// RFC 4648 base32 without padding.
func GenerateTOTPSecret() (string, error) {
	raw := make([]byte, totpSecretBytes)
	if _, err := rand.Read(raw); err != nil {
		return "", fmt.Errorf("generate totp secret: %w", err)
	}
	return base32.StdEncoding.WithPadding(base32.NoPadding).EncodeToString(raw), nil
}

// TOTPStep returns the 30-second counter of t.
func TOTPStep(t time.Time) int64 {
	return t.Unix() / int64(TOTPPeriod/time.Second)
}

func decodeTOTPSecret(secret string) ([]byte, error) {
	clean := strings.ToUpper(strings.TrimSpace(secret))
	if clean == "" {
		return nil, errors.New("empty totp secret")
	}
	key, err := base32.StdEncoding.WithPadding(base32.NoPadding).DecodeString(clean)
	if err != nil {
		return nil, fmt.Errorf("decode totp secret: %w", err)
	}
	if len(key) == 0 {
		return nil, errors.New("empty totp secret")
	}
	return key, nil
}

func hotpCode(key []byte, counter uint64) string {
	var msg [8]byte
	binary.BigEndian.PutUint64(msg[:], counter)
	mac := hmac.New(sha1.New, key)
	_, _ = mac.Write(msg[:])
	sum := mac.Sum(nil)
	offset := sum[len(sum)-1] & 0x0f
	value := (uint32(sum[offset])&0x7f)<<24 |
		uint32(sum[offset+1])<<16 |
		uint32(sum[offset+2])<<8 |
		uint32(sum[offset+3])
	return fmt.Sprintf("%06d", value%1_000_000)
}

// TOTPCode computes the 6-digit HMAC-SHA1 code for secret at time t.
func TOTPCode(secret string, t time.Time) (string, error) {
	key, err := decodeTOTPSecret(secret)
	if err != nil {
		return "", err
	}
	step := TOTPStep(t)
	if step < 0 {
		return "", errors.New("totp time before unix epoch")
	}
	return hotpCode(key, uint64(step)), nil
}

// VerifyTOTP checks code against secret for the ±1 step window around now in
// constant time. Steps at or before lastStep are rejected to prevent replays.
func VerifyTOTP(secret, code string, now time.Time, lastStep int64) (int64, bool) {
	key, err := decodeTOTPSecret(secret)
	if err != nil {
		return 0, false
	}
	code = strings.TrimSpace(code)
	if len(code) != TOTPDigits {
		return 0, false
	}
	nowStep := TOTPStep(now)
	matched := int64(-1)
	for _, candidate := range []int64{nowStep - 1, nowStep, nowStep + 1} {
		if candidate < 0 {
			continue
		}
		expected := hotpCode(key, uint64(candidate))
		if subtle.ConstantTimeCompare([]byte(expected), []byte(code)) == 1 {
			matched = candidate
		}
	}
	if matched < 0 || matched <= lastStep {
		return 0, false
	}
	return matched, true
}

// HashRecoveryCode returns the lowercase hex SHA-256 of the normalized
// (trimmed, uppercase) recovery code.
func HashRecoveryCode(code string) string {
	sum := sha256.Sum256([]byte(strings.ToUpper(strings.TrimSpace(code))))
	return hex.EncodeToString(sum[:])
}

// GenerateRecoveryCodes returns ten unique single-use recovery codes (five
// random bytes rendered as 10 uppercase hex characters) and their hashes.
func GenerateRecoveryCodes() (codes, hashes []string, err error) {
	codes = make([]string, 0, recoveryCount)
	hashes = make([]string, 0, recoveryCount)
	seen := make(map[string]bool, recoveryCount)
	raw := make([]byte, recoveryCodeLen)
	for len(codes) < recoveryCount {
		if _, err := rand.Read(raw); err != nil {
			return nil, nil, fmt.Errorf("generate recovery code: %w", err)
		}
		code := strings.ToUpper(hex.EncodeToString(raw))
		if seen[code] {
			continue
		}
		seen[code] = true
		codes = append(codes, code)
		hashes = append(hashes, HashRecoveryCode(code))
	}
	return codes, hashes, nil
}

// MatchRecoveryHash compares a normalized recovery code against stored hashes
// in constant time and returns the matching stored hash.
func MatchRecoveryHash(hashes []string, code string) (string, bool) {
	normalized := strings.ToUpper(strings.TrimSpace(code))
	if normalized == "" {
		return "", false
	}
	want := HashRecoveryCode(normalized)
	matched := ""
	for _, hash := range hashes {
		if subtle.ConstantTimeCompare([]byte(hash), []byte(want)) == 1 {
			matched = hash
		}
	}
	if matched == "" {
		return "", false
	}
	return matched, true
}

// OTPAuthURI builds the enrollment URI for authenticator apps.
func OTPAuthURI(issuer, account, secret string) string {
	escapeQuery := func(v string) string {
		return strings.ReplaceAll(url.QueryEscape(v), "+", "%20")
	}
	return "otpauth://totp/" + url.PathEscape(issuer) + ":" + url.PathEscape(account) +
		"?secret=" + escapeQuery(secret) +
		"&issuer=" + escapeQuery(issuer) +
		"&algorithm=SHA1&digits=6&period=30"
}
