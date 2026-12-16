package store

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"errors"
	"fmt"
)

const masterKeyLen = 32

// ErrOpenSecret is deliberately generic: it does not reveal whether the key
// or the ciphertext was wrong.
var ErrOpenSecret = errors.New("cannot decrypt secret: wrong master key or corrupted data")

func newGCM(masterKey []byte) (cipher.AEAD, error) {
	if len(masterKey) != masterKeyLen {
		return nil, fmt.Errorf("master key must be %d bytes, got %d", masterKeyLen, len(masterKey))
	}
	blk, err := aes.NewCipher(masterKey)
	if err != nil {
		return nil, fmt.Errorf("init cipher: %w", err)
	}
	return cipher.NewGCM(blk)
}

// SealSecret encrypts plaintext with AES-256-GCM under masterKey using a fresh
// random nonce, binding aad; the result is nonce || ciphertext.
func SealSecret(masterKey, plaintext []byte, aad string) ([]byte, error) {
	gcm, err := newGCM(masterKey)
	if err != nil {
		return nil, err
	}
	nonce := make([]byte, gcm.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return nil, fmt.Errorf("generate nonce: %w", err)
	}
	return gcm.Seal(nonce, nonce, plaintext, []byte(aad)), nil
}

// OpenSecret decrypts a value produced by Seal with the same aad. A wrong key,
// wrong aad or tampered input fails closed with ErrOpenSecret.
func OpenSecret(masterKey, sealed []byte, aad string) ([]byte, error) {
	gcm, err := newGCM(masterKey)
	if err != nil {
		return nil, err
	}
	if len(sealed) < gcm.NonceSize()+gcm.Overhead() {
		return nil, ErrOpenSecret
	}
	nonce, ct := sealed[:gcm.NonceSize()], sealed[gcm.NonceSize():]
	pt, err := gcm.Open(nil, nonce, ct, []byte(aad))
	if err != nil {
		return nil, ErrOpenSecret
	}
	return pt, nil
}
