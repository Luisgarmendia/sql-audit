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
