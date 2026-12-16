package store

import (
	"bytes"
	"errors"
	"testing"
)

func TestSealOpenRoundTrip(t *testing.T) {
	key := bytes.Repeat([]byte{7}, 32)
	a, err := SealSecret(key, []byte("secret"), "aad")
	if err != nil {
		t.Fatal(err)
	}
	b, _ := SealSecret(key, []byte("secret"), "aad")
	if bytes.Equal(a, b) {
		t.Fatal("two seals of the same plaintext are identical; nonce not random")
	}
	if bytes.Contains(a, []byte("secret")) {
		t.Fatal("sealed blob contains plaintext")
	}
	got, err := OpenSecret(key, a, "aad")
	if err != nil || string(got) != "secret" {
		t.Fatalf("open = %q, %v", got, err)
	}
}

func TestOpenFailsClosed(t *testing.T) {
	key := bytes.Repeat([]byte{7}, 32)
	sealed, _ := SealSecret(key, []byte("secret"), "aad")
	tampered := append([]byte(nil), sealed...)
	tampered[len(tampered)-1] ^= 1
	for name, c := range map[string]struct {
		key, blob []byte
		aad       string
	}{
		"wrong key": {bytes.Repeat([]byte{8}, 32), sealed, "aad"},
		"wrong aad": {key, sealed, "other"},
		"tampered":  {key, tampered, "aad"},
		"too short": {key, []byte{1, 2}, "aad"},
	} {
		if _, err := OpenSecret(c.key, c.blob, c.aad); !errors.Is(err, ErrOpenSecret) {
			t.Errorf("%s: err = %v, want ErrOpenSecret", name, err)
		}
	}
	if _, err := SealSecret([]byte("short"), []byte("x"), "aad"); err == nil {
		t.Error("seal with short key succeeded")
	}
}
