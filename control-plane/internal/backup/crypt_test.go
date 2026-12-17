package backup

import (
	"bytes"
	"errors"
	"strings"
	"testing"
)

const testPass = "correct horse battery"

func TestEncryptDecryptRoundTrip(t *testing.T) {
	plain := []byte("PK\x03\x04 pretend zip payload")
	enc, err := Encrypt(plain, testPass)
	if err != nil {
		t.Fatalf("encrypt: %v", err)
	}
	if !IsEncrypted(enc) {
		t.Fatal("IsEncrypted = false for encrypted output")
	}
	if bytes.Contains(enc, plain) {
		t.Fatal("ciphertext contains plaintext")
	}
	got, err := Decrypt(enc, testPass)
	if err != nil {
		t.Fatalf("decrypt: %v", err)
	}
	if !bytes.Equal(got, plain) {
		t.Fatal("round trip mismatch")
	}
	enc2, _ := Encrypt(plain, testPass)
	if bytes.Equal(enc, enc2) {
		t.Fatal("two encryptions are identical (salt/nonce not random)")
	}
	if IsEncrypted(plain) {
		t.Fatal("IsEncrypted = true for plain zip")
	}
}

func TestDecryptWrongPassphrase(t *testing.T) {
	enc, _ := Encrypt([]byte("data"), testPass)
	_, err := Decrypt(enc, "another passphrase!")
	if !errors.Is(err, ErrWrongPassphrase) {
		t.Fatalf("err = %v, want ErrWrongPassphrase", err)
	}
	if strings.Contains(err.Error(), "another passphrase!") {
		t.Fatal("error leaks passphrase")
	}
}

func TestDecryptTamperedFails(t *testing.T) {
	enc, _ := Encrypt([]byte("some payload bytes"), testPass)
	for _, i := range []int{len(magic) + 1 /* kdf id */, len(magic) + 3 /* salt */, len(enc) / 2, len(enc) - 1} {
		bad := append([]byte(nil), enc...)
		bad[i] ^= 0x01
		if _, err := Decrypt(bad, testPass); err == nil {
			t.Fatalf("tampered byte %d accepted", i)
		}
	}
	if _, err := Decrypt(enc[:len(enc)-5], testPass); err == nil {
		t.Fatal("truncated file accepted")
	}
	if _, err := Decrypt(enc[:10], testPass); err == nil {
		t.Fatal("short file accepted")
	}
}

func TestEncryptRejectsShortPassphrase(t *testing.T) {
	if _, err := Encrypt([]byte("x"), "short"); err == nil {
		t.Fatal("short passphrase accepted")
	}
}

func TestProductionKDFParams(t *testing.T) {
	if writeParams != (kdfParams{time: 3, memKiB: 64 * 1024, threads: 4}) {
		t.Fatalf("production params = %+v, want t=3 m=64MiB p=4", writeParams)
	}
	restore := UseCheapKDFForTests()
	if writeParams.memKiB >= 64*1024 {
		t.Fatal("cheap KDF not applied")
	}
	restore()
	if writeParams != (kdfParams{time: 3, memKiB: 64 * 1024, threads: 4}) {
		t.Fatalf("params not restored: %+v", writeParams)
	}
}

func TestDecryptKDFParamAllowList(t *testing.T) {
	cases := []struct {
		name string
		t, m uint32
		p    uint8
		ok   bool
	}{
		{"current", 3, 64 * 1024, 4, true},
		{"future max", 4, 256 * 1024, 8, true},
		{"memory too high", 3, 256*1024 + 1, 4, false},
		{"old max memory", 3, 1 << 20, 4, false},
		{"time too high", 5, 64 * 1024, 4, false},
		{"threads too high", 3, 64 * 1024, 9, false},
		{"below current", 1, 8, 1, false},
		{"zero", 0, 0, 0, false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := kdfAllowed(tc.t, tc.m, tc.p); got != tc.ok {
				t.Fatalf("kdfAllowed(%d,%d,%d) = %v, want %v", tc.t, tc.m, tc.p, got, tc.ok)
			}
		})
	}
	// A hostile header is rejected before the KDF runs (fast, no 1 GiB alloc).
	enc, _ := Encrypt([]byte("x"), testPass)
	pos := len(magic) + 3 + int(enc[len(magic)+2])
	bad := append([]byte(nil), enc...)
	bad[pos+4], bad[pos+5], bad[pos+6], bad[pos+7] = 0x40, 0, 0, 0 // 1 GiB
	if _, err := Decrypt(bad, testPass); err == nil || errors.Is(err, ErrWrongPassphrase) {
		t.Fatalf("hostile params err = %v, want invalid kdf parameters", err)
	}
}
