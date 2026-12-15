package factory

import (
	"bytes"
	"crypto/rand"
	"testing"
)

func testKey(t *testing.T) []byte {
	t.Helper()
	k := make([]byte, 32)
	if _, err := rand.Read(k); err != nil {
		t.Fatal(err)
	}
	return k
}

func TestSealSecretRoundTripAndRandomNonce(t *testing.T) {
	key := testKey(t)
	pt := []byte("Sup3r-Secret!")
	a, err := sealSecret(key, pt)
	if err != nil {
		t.Fatalf("seal: %v", err)
	}
	if len(a) < 12+len(pt)+16 {
		t.Fatalf("sealed length %d too short for nonce+tag", len(a))
	}
	if bytes.Contains(a, pt) {
		t.Fatal("sealed secret contains plaintext")
	}
	b, err := sealSecret(key, pt)
	if err != nil {
		t.Fatalf("second seal: %v", err)
	}
	if bytes.Equal(a, b) {
		t.Fatal("same plaintext sealed to identical bytes; nonce is not random")
	}
	for i, sealed := range [][]byte{a, b} {
		got, err := openSecret(key, sealed)
		if err != nil {
			t.Fatalf("open %d: %v", i, err)
		}
		if !bytes.Equal(got, pt) {
			t.Fatalf("open %d = %q, want %q", i, got, pt)
		}
	}
}

func TestSealSecretRejectsBadMasterKey(t *testing.T) {
	pt := []byte("Sup3r-Secret!")
	for _, k := range [][]byte{nil, make([]byte, 16), make([]byte, 31), make([]byte, 33)} {
		if _, err := sealSecret(k, pt); err == nil {
			t.Fatalf("master key len %d accepted", len(k))
		} else if bytes.Contains([]byte(err.Error()), pt) {
			t.Fatalf("error leaks plaintext: %v", err)
		}
	}
}

func TestOpenSecretFailsClosed(t *testing.T) {
	key := testKey(t)
	other := testKey(t)
	sealed, err := sealSecret(key, []byte("Sup3r-Secret!"))
	if err != nil {
		t.Fatal(err)
	}
	corrupted := append([]byte(nil), sealed...)
	corrupted[len(corrupted)-1] ^= 0x01
	tamperedNonce := append([]byte(nil), sealed...)
	tamperedNonce[0] ^= 0x01
	cases := []struct {
		name   string
		key    []byte
		sealed []byte
	}{
		{"wrong key", other, sealed},
		{"nil key", nil, sealed},
		{"16-byte key", make([]byte, 16), sealed},
		{"33-byte key", make([]byte, 33), sealed},
		{"empty input", key, nil},
		{"short input", key, []byte{1, 2, 3}},
		{"truncated nonce", key, sealed[:11]},
		{"truncated tag", key, sealed[:len(sealed)-1]},
		{"corrupted ciphertext", key, corrupted},
		{"tampered nonce", key, tamperedNonce},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			pt, err := openSecret(tc.key, tc.sealed)
			if err == nil {
				t.Fatalf("open succeeded, got %q", pt)
			}
			if pt != nil {
				t.Fatalf("plaintext returned on error: %q", pt)
			}
		})
	}
}
