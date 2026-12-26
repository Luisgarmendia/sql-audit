package store

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
)

func mfaTestHash(code string) string {
	sum := sha256.Sum256([]byte(strings.ToUpper(strings.TrimSpace(code))))
	return hex.EncodeToString(sum[:])
}

func TestMFAEnrollmentSealedSecretAndRoundTrip(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	key := bytes.Repeat([]byte{5}, 32)
	wrongKey := bytes.Repeat([]byte{6}, 32)
	now := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	secret := "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
	codes := []string{"AAAAAAAAAA", "BBBBBBBBBB"}
	hashes := []string{mfaTestHash(codes[0]), mfaTestHash(codes[1])}

	if _, ok, err := st.GetMFAEnrollment(ctx, key, "alice"); ok || err != nil {
		t.Fatalf("missing enrollment = ok %v err %v", ok, err)
	}
	if err := st.CreateMFAEnrollment(ctx, key, " Alice ", secret, hashes, now); err != nil {
		t.Fatal(err)
	}
	got, ok, err := st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || !ok {
		t.Fatalf("get = %+v, ok %v, err %v", got, ok, err)
	}
	if got.Username != "alice" || got.Secret != secret || !got.Pending || got.LastStep != 0 || got.ConfirmedAt != nil ||
		!got.CreatedAt.Equal(now) || len(got.RecoveryHashes) != 2 || got.RecoveryHashes[0] != hashes[0] || got.RecoveryHashes[1] != hashes[1] {
		t.Fatalf("enrollment = %+v, want normalized pending round trip", got)
	}
	if _, _, err := st.GetMFAEnrollment(ctx, wrongKey, "alice"); !errors.Is(err, ErrOpenSecret) {
		t.Fatalf("wrong key err = %v, want ErrOpenSecret", err)
	}

	var rawSecret, rawHashes, rawCreated string
	var pending, lastStep int
	var confirmed *string
	if err := st.db.QueryRowContext(ctx, `SELECT secret, pending, recovery_hashes, last_step, created_at, confirmed_at
		FROM mfa_enrollments WHERE username = ?`, "alice").Scan(&rawSecret, &pending, &rawHashes, &lastStep, &rawCreated, &confirmed); err != nil {
		t.Fatal(err)
	}
	if rawSecret == secret || strings.Contains(rawSecret, secret) {
		t.Fatalf("stored secret %q leaks plaintext", rawSecret)
	}
	blob, err := base64.StdEncoding.DecodeString(rawSecret)
	if err != nil {
		t.Fatalf("stored secret is not base64: %v", err)
	}
	if bytes.Contains(blob, []byte(secret)) {
		t.Fatal("sealed blob contains the plaintext secret")
	}
	if strings.Contains(rawHashes, codes[0]) || strings.Contains(rawHashes, codes[1]) {
		t.Fatalf("stored recovery hashes %q leak plaintext codes", rawHashes)
	}
	if !strings.Contains(rawHashes, hashes[0]) || !strings.Contains(rawHashes, hashes[1]) {
		t.Fatalf("stored recovery hashes %q missing hashes", rawHashes)
	}
	if pending != 1 || lastStep != 0 || confirmed != nil {
		t.Fatalf("stored pending=%d last_step=%d confirmed=%v, want 1/0/nil", pending, lastStep, confirmed)
	}
	if !strings.HasSuffix(rawCreated, "Z") {
		t.Fatalf("created_at %q is not UTC RFC3339", rawCreated)
	}
	if ts, err := time.Parse(timeLayout, rawCreated); err != nil || !ts.Equal(now) {
		t.Fatalf("created_at %q = %v, %v; want %v", rawCreated, ts, err, now)
	}
}

func TestMFAEnrollmentLifecycle(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	key := bytes.Repeat([]byte{7}, 32)
	now := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	secret1 := "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
	secret2 := "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"

	if err := st.CreateMFAEnrollment(ctx, key, "alice", secret1, []string{"h1"}, now); err != nil {
		t.Fatal(err)
	}
	// Re-enrolling while pending replaces the pending secret and resets state.
	if err := st.CreateMFAEnrollment(ctx, key, "alice", secret2, []string{"h2", "h3"}, now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	got, ok, err := st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || !ok || got.Secret != secret2 || !got.Pending || got.LastStep != 0 || len(got.RecoveryHashes) != 2 {
		t.Fatalf("replaced pending = %+v, ok %v, err %v", got, ok, err)
	}
	confirmAt := now.Add(2 * time.Minute)
	if ok, err := st.ConfirmMFAEnrollment(ctx, " ALICE ", confirmAt, 100); err != nil || !ok {
		t.Fatalf("confirm = %v, %v", ok, err)
	}
	got, ok, err = st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || !ok || got.Pending || got.ConfirmedAt == nil || !got.ConfirmedAt.Equal(confirmAt) || got.LastStep != 100 {
		t.Fatalf("confirmed = %+v, ok %v, err %v", got, ok, err)
	}
	if ok, err := st.ConfirmMFAEnrollment(ctx, "alice", confirmAt, 101); err != nil || ok {
		t.Fatalf("second confirm = %v, %v; want false", ok, err)
	}
	if err := st.CreateMFAEnrollment(ctx, key, "alice", secret1, []string{"h4"}, now.Add(3*time.Minute)); !errors.Is(err, ErrMFAAlreadyEnrolled) {
		t.Fatalf("enroll while confirmed err = %v, want ErrMFAAlreadyEnrolled", err)
	}
	if got, _, _ := st.GetMFAEnrollment(ctx, key, "alice"); got.Secret != secret2 || got.Pending || got.LastStep != 100 || len(got.RecoveryHashes) != 2 {
		t.Fatalf("rejected enroll altered enrollment: %+v", got)
	}
	for _, tc := range []struct {
		step int64
		want bool
	}{{100, false}, {99, false}, {101, true}, {101, false}, {102, true}} {
		ok, err := st.AcceptMFAStep(ctx, "alice", tc.step)
		if err != nil || ok != tc.want {
			t.Fatalf("AcceptMFAStep(%d) = %v, %v; want %v", tc.step, ok, err, tc.want)
		}
	}
	if got, _, _ := st.GetMFAEnrollment(ctx, key, "alice"); got.LastStep != 102 {
		t.Fatalf("last_step = %d, want 102", got.LastStep)
	}

	if err := st.CreateMFAEnrollment(ctx, key, "bob", secret1, []string{"b1"}, now); err != nil {
		t.Fatal(err)
	}
	deleted, err := st.DeleteMFAEnrollment(ctx, "  ALICE ")
	if err != nil || !deleted {
		t.Fatalf("delete alice = %v, %v", deleted, err)
	}
	if _, ok, err := st.GetMFAEnrollment(ctx, key, "alice"); ok || err != nil {
		t.Fatalf("alice after delete ok=%v err=%v", ok, err)
	}
	if deleted, err := st.DeleteMFAEnrollment(ctx, "alice"); err != nil || deleted {
		t.Fatalf("second delete = %v, %v; want false", deleted, err)
	}
	if got, ok, err := st.GetMFAEnrollment(ctx, key, "BOB"); err != nil || !ok || got.Username != "bob" {
		t.Fatalf("bob affected by alice delete: %+v ok=%v err=%v", got, ok, err)
	}
}

func TestMFARecoveryHashSingleUse(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	key := bytes.Repeat([]byte{8}, 32)
	now := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	secret := "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
	if err := st.CreateMFAEnrollment(ctx, key, "alice", secret, []string{"h1", "h2", "h3"}, now); err != nil {
		t.Fatal(err)
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "alice", "h1"); err != nil || ok {
		t.Fatalf("consume while pending = %v, %v; want false", ok, err)
	}
	if ok, err := st.ConfirmMFAEnrollment(ctx, "alice", now, 10); err != nil || !ok {
		t.Fatalf("confirm = %v, %v", ok, err)
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "ALICE", "h2"); err != nil || !ok {
		t.Fatalf("consume h2 = %v, %v; want true", ok, err)
	}
	got, _, err := st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || len(got.RecoveryHashes) != 2 || got.RecoveryHashes[0] != "h1" || got.RecoveryHashes[1] != "h3" {
		t.Fatalf("after consume = %+v, err %v", got.RecoveryHashes, err)
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "alice", "h2"); err != nil || ok {
		t.Fatalf("second consume h2 = %v, %v; want false", ok, err)
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "alice", "missing"); err != nil || ok {
		t.Fatalf("consume missing = %v, %v; want false", ok, err)
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "nobody", "h1"); err != nil || ok {
		t.Fatalf("consume unknown user = %v, %v; want false", ok, err)
	}
	var n int
	if err := st.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM mfa_enrollments WHERE username = 'alice'`).Scan(&n); err != nil || n != 1 {
		t.Fatalf("rejected consumes changed rows: %d, %v", n, err)
	}
}

func TestLegacyRecoveryCodeVerifiesOnceThenUpgrades(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	key := bytes.Repeat([]byte{8}, 32)
	now := time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)
	secret := "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
	const code1, code2 = "A1B2C3D4E5", "0F1E2D3C4B"
	legacy := func(code string) string {
		sum := sha256.Sum256([]byte(code))
		return hex.EncodeToString(sum[:])
	}
	hashes := []string{legacy(code1), legacy(code2)}
	if err := st.CreateMFAEnrollment(ctx, key, "alice", secret, hashes, now); err != nil {
		t.Fatal(err)
	}
	if ok, err := st.ConfirmMFAEnrollment(ctx, "alice", now, 10); err != nil || !ok {
		t.Fatalf("confirm = %v, %v", ok, err)
	}
	matched, ok := auth.MatchRecoveryHash(key, hashes, code1)
	if !ok || matched != hashes[0] {
		t.Fatalf("legacy match = %q, %v; want %q, true", matched, ok, hashes[0])
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "alice", matched); err != nil || !ok {
		t.Fatalf("consume legacy = %v, %v; want true", ok, err)
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "alice", matched); err != nil || ok {
		t.Fatalf("reuse consumed legacy hash = %v, %v; want false", ok, err)
	}
	got, _, err := st.GetMFAEnrollment(ctx, key, "alice")
	if err != nil || len(got.RecoveryHashes) != 1 {
		t.Fatalf("after legacy consume = %+v, err %v", got, err)
	}
	if auth.IsLegacyRecoveryHash(got.RecoveryHashes[0]) {
		t.Fatalf("remaining hash %q was not upgraded to the keyed format", got.RecoveryHashes[0])
	}
	matched2, ok := auth.MatchRecoveryHash(key, got.RecoveryHashes, code2)
	if !ok || matched2 != got.RecoveryHashes[0] {
		t.Fatalf("upgraded remaining legacy code match = %q, %v; want %q, true", matched2, ok, got.RecoveryHashes[0])
	}
	if ok, err := st.ConsumeMFARecoveryHash(ctx, key, "alice", matched2); err != nil || !ok {
		t.Fatalf("consume upgraded legacy = %v, %v; want true", ok, err)
	}
	if got, _, _ := st.GetMFAEnrollment(ctx, key, "alice"); len(got.RecoveryHashes) != 0 {
		t.Fatalf("recovery hashes left = %+v, want empty", got.RecoveryHashes)
	}
}
