// Package backup encrypts and decrypts control-plane backup archives with a
// user passphrase (.sqlbackup files).
//
// File layout (all integers big-endian):
//
//	magic     "SQLAUDIT-BACKUP\x00" (16 bytes)
//	version   1 byte (1)
//	kdf id    1 byte (1 = argon2id)
//	salt len  1 byte (16..32)
//	salt      salt len random bytes
//	time      uint32 argon2id iterations
//	memory    uint32 argon2id memory in KiB
//	threads   1 byte argon2id parallelism
//	nonce     12 bytes AES-256-GCM nonce
//	ciphertext + 16-byte GCM tag (plaintext is the backup ZIP)
//
// Every header byte is authenticated as GCM additional data. The KDF
// parameters live in the header so they can be raised later without breaking
// old files. The whole archive is processed in memory.
package backup

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/binary"
	"errors"
	"fmt"
	"unicode/utf8"

	"golang.org/x/crypto/argon2"
)

const (
	magic            = "SQLAUDIT-BACKUP\x00"
	formatVersion    = 1
	kdfArgon2id      = 1
	saltSize         = 16
	nonceSize        = 12
	keySize          = 32
	gcmTagSize       = 16
	MinPassphraseLen = 12
	MaxPassphraseLen = 1024

	defaultTime    = 3
	defaultMemKiB  = 64 * 1024
	defaultThreads = 4

	// Upper bounds accepted on decrypt for files written by a future version.
	// Decrypt only runs the KDF for the exact parameters this version writes
	// or for values in [default, max], so a hostile header cannot demand
	// unbounded CPU or memory before the GCM tag is checked.
	maxTime    = 4
	maxMemKiB  = 256 * 1024 // 256 MiB
	maxThreads = 8
)

// kdfParams are the argon2id cost parameters written by Encrypt.
type kdfParams struct {
	time    uint32
	memKiB  uint32
	threads uint8
}

var writeParams = kdfParams{time: defaultTime, memKiB: defaultMemKiB, threads: defaultThreads}

// UseCheapKDFForTests lowers the argon2id cost so tests do not pay for a
// 64 MiB derivation on every call. It affects Encrypt and what Decrypt
// accepts, and returns a function that restores the production parameters.
// Never call it from non-test code.
func UseCheapKDFForTests() (restore func()) {
	prev := writeParams
	writeParams = kdfParams{time: 1, memKiB: 8, threads: 1}
	return func() { writeParams = prev }
}

// kdfAllowed reports whether Decrypt may run the KDF with the header values.
func kdfAllowed(t, m uint32, p uint8) bool {
	if (kdfParams{t, m, p}) == writeParams {
		return true
	}
	return t >= defaultTime && t <= maxTime &&
		m >= defaultMemKiB && m <= maxMemKiB &&
		p >= defaultThreads && p <= maxThreads
}

// ErrWrongPassphrase is returned when authentication fails: the passphrase is
// wrong or the file was modified.
var ErrWrongPassphrase = errors.New("wrong passphrase or corrupted backup")

// IsEncrypted reports whether data starts with the .sqlbackup magic.
func IsEncrypted(data []byte) bool {
	return len(data) >= len(magic) && string(data[:len(magic)]) == magic
}

func deriveKey(pass string, salt []byte, t, mKiB uint32, p uint8) []byte {
	return argon2.IDKey([]byte(pass), salt, t, mKiB, p, keySize)
}

// Encrypt seals plain (the backup ZIP) with a key derived from pass.
func Encrypt(plain []byte, pass string) ([]byte, error) {
	if n := utf8.RuneCountInString(pass); n < MinPassphraseLen || n > MaxPassphraseLen {
		return nil, fmt.Errorf("passphrase must be between %d and %d characters", MinPassphraseLen, MaxPassphraseLen)
	}
	salt := make([]byte, saltSize)
	nonce := make([]byte, nonceSize)
	if _, err := rand.Read(salt); err != nil {
		return nil, fmt.Errorf("generate salt: %w", err)
	}
	if _, err := rand.Read(nonce); err != nil {
		return nil, fmt.Errorf("generate nonce: %w", err)
	}
	header := make([]byte, 0, len(magic)+3+len(salt)+9+nonceSize)
	header = append(header, magic...)
	header = append(header, formatVersion, kdfArgon2id, byte(len(salt)))
	header = append(header, salt...)
	kp := writeParams
	header = binary.BigEndian.AppendUint32(header, kp.time)
	header = binary.BigEndian.AppendUint32(header, kp.memKiB)
	header = append(header, kp.threads)
	header = append(header, nonce...)

	gcm, err := newGCM(deriveKey(pass, salt, kp.time, kp.memKiB, kp.threads))
	if err != nil {
		return nil, err
	}
	out := make([]byte, 0, len(header)+len(plain)+gcmTagSize)
	out = append(out, header...)
	return gcm.Seal(out, nonce, plain, header), nil
}

// Decrypt authenticates and decrypts a .sqlbackup file.
func Decrypt(data []byte, pass string) ([]byte, error) {
	if !IsEncrypted(data) {
		return nil, errors.New("not an encrypted backup file")
	}
	pos := len(magic)
	need := func(n int) error {
		if len(data)-pos < n {
			return errors.New("encrypted backup is truncated")
		}
		return nil
	}
	if err := need(3); err != nil {
		return nil, err
	}
	if v := data[pos]; v != formatVersion {
		return nil, fmt.Errorf("unsupported backup format version %d", v)
	}
	if k := data[pos+1]; k != kdfArgon2id {
		return nil, fmt.Errorf("unsupported backup kdf %d", k)
	}
	saltLen := int(data[pos+2])
	pos += 3
	if saltLen < 16 || saltLen > 32 {
		return nil, errors.New("invalid backup salt length")
	}
	if err := need(saltLen + 9 + nonceSize + gcmTagSize); err != nil {
		return nil, err
	}
	salt := data[pos : pos+saltLen]
	pos += saltLen
	t := binary.BigEndian.Uint32(data[pos:])
	m := binary.BigEndian.Uint32(data[pos+4:])
	p := data[pos+8]
	pos += 9
	if !kdfAllowed(t, m, p) {
		return nil, errors.New("invalid backup kdf parameters")
	}
	nonce := data[pos : pos+nonceSize]
	pos += nonceSize
	header := data[:pos]

	gcm, err := newGCM(deriveKey(pass, salt, t, m, p))
	if err != nil {
		return nil, err
	}
	plain, err := gcm.Open(nil, nonce, data[pos:], header)
	if err != nil {
		return nil, ErrWrongPassphrase
	}
	return plain, nil
}

func newGCM(key []byte) (cipher.AEAD, error) {
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, fmt.Errorf("init cipher: %w", err)
	}
	gcm, err := cipher.NewGCM(block)
	if err != nil {
		return nil, fmt.Errorf("init gcm: %w", err)
	}
	return gcm, nil
}
