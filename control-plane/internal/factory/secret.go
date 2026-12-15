package factory

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"errors"
	"fmt"
)

const (
	masterKeyLen = 32
	secretAAD    = "sqlaudit-sql-password-v1"
)

// errSecretDecrypt is deliberately generic: it does not reveal whether the
// key or the ciphertext was wrong.
var errSecretDecrypt = errors.New("cannot decrypt secret: wrong master key or corrupted data")

func checkMasterKey(masterKey []byte) error {
	if len(masterKey) != masterKeyLen {
		return fmt.Errorf("master key must be %d bytes, got %d", masterKeyLen, len(masterKey))
	}
	return nil
}

// sealSecret encrypts plaintext with AES-256-GCM under masterKey using a
// fresh random nonce; the result is nonce || ciphertext (S13).
func sealSecret(masterKey, plaintext []byte) ([]byte, error) {
	if err := checkMasterKey(masterKey); err != nil {
		return nil, err
	}
	gcm, err := newGCM(masterKey)
	if err != nil {
		return nil, err
	}
	nonce := make([]byte, gcm.NonceSize())
	if _, err := rand.Read(nonce); err != nil {
		return nil, fmt.Errorf("generate nonce: %w", err)
	}
	return gcm.Seal(nonce, nonce, plaintext, []byte(secretAAD)), nil
}

// openSecret decrypts a nonce || ciphertext value produced by sealSecret. A
// wrong master key or tampered input fails closed.
func openSecret(masterKey, sealed []byte) ([]byte, error) {
	if err := checkMasterKey(masterKey); err != nil {
		return nil, err
	}
	gcm, err := newGCM(masterKey)
	if err != nil {
		return nil, err
	}
	if len(sealed) < gcm.NonceSize()+gcm.Overhead() {
		return nil, errSecretDecrypt
	}
	nonce, ct := sealed[:gcm.NonceSize()], sealed[gcm.NonceSize():]
	pt, err := gcm.Open(nil, nonce, ct, []byte(secretAAD))
	if err != nil {
		return nil, errSecretDecrypt
	}
	return pt, nil
}

func newGCM(masterKey []byte) (cipher.AEAD, error) {
	blk, err := aes.NewCipher(masterKey)
	if err != nil {
		return nil, fmt.Errorf("init cipher: %w", err)
	}
	return cipher.NewGCM(blk)
}
