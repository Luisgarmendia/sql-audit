// Package archive implements the signed cold archive: the Ed25519 signing key,
// the per-day export files (gzip JSON lines, manifest, detached signature) and
// their verification. It never touches the database; callers stream events in.
package archive

import (
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"encoding/hex"
	"encoding/pem"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sync"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	// KeyFileName is the sealed signing key file in the data directory.
	KeyFileName = "archive-signing.key.enc"

	keyAAD = "sqlaudit-archive-signing-key-v1"
)

var keyMu sync.Mutex

// Key is the archive signing key pair.
type Key struct {
	// ID identifies the public key in manifests.
	ID   string
	priv ed25519.PrivateKey
}

// Public returns the verification key.
func (k *Key) Public() ed25519.PublicKey { return k.priv.Public().(ed25519.PublicKey) }

// Sign returns the detached Ed25519 signature of msg.
func (k *Key) Sign(msg []byte) []byte { return ed25519.Sign(k.priv, msg) }

// PublicPEM returns the public key as a PKIX "PUBLIC KEY" PEM block.
func (k *Key) PublicPEM() []byte {
	der, err := x509.MarshalPKIXPublicKey(k.Public())
	if err != nil { // cannot happen for an ed25519 key
		return nil
	}
	return pem.EncodeToMemory(&pem.Block{Type: "PUBLIC KEY", Bytes: der})
}

// KeyID returns the identifier of a public key: "ed25519:" plus the first 16
// hex characters of its SHA-256.
func KeyID(pub ed25519.PublicKey) string {
	sum := sha256.Sum256(pub)
	return "ed25519:" + hex.EncodeToString(sum[:8])
}

func newKey(priv ed25519.PrivateKey) *Key {
	return &Key{ID: KeyID(priv.Public().(ed25519.PublicKey)), priv: priv}
}

// EnsureKey loads the signing key from dataDir, generating and storing it on
// first use. The 32-byte seed is sealed with the master key (AES-256-GCM, like
// the CA key) and written with mode 0600. An existing file that cannot be
// opened (wrong master key, corruption) is an error: the key is never
// regenerated over it.
func EnsureKey(dataDir string, masterKey []byte) (*Key, error) {
	if dataDir == "" {
		return nil, errors.New("archive signing key: data directory is not configured")
	}
	keyMu.Lock()
	defer keyMu.Unlock()
	path := filepath.Join(dataDir, KeyFileName)
	switch _, err := os.Stat(path); {
	case err == nil:
		return EnsureKeyExisting(path, masterKey)
	case !errors.Is(err, os.ErrNotExist):
		return nil, fmt.Errorf("read %s: %w", KeyFileName, err)
	}
	seed := make([]byte, ed25519.SeedSize)
	if _, err := rand.Read(seed); err != nil {
		return nil, fmt.Errorf("generate archive signing key: %w", err)
	}
	defer clear(seed)
	sealed, err := store.SealSecret(masterKey, seed, keyAAD)
	if err != nil {
		return nil, fmt.Errorf("seal archive signing key: %w", err)
	}
	if err := os.MkdirAll(dataDir, 0o700); err != nil {
		return nil, fmt.Errorf("create data directory: %w", err)
	}
	if err := installNew(dataDir, path, sealed); err != nil {
		if errors.Is(err, os.ErrExist) {
			// Another process created the key first: use it, never replace it.
			return EnsureKeyExisting(path, masterKey)
		}
		return nil, err
	}
	return newKey(ed25519.NewKeyFromSeed(seed)), nil
}

// EnsureKeyExisting loads an existing sealed key file.
func EnsureKeyExisting(path string, masterKey []byte) (*Key, error) {
	sealed, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("read %s: %w", KeyFileName, err)
	}
	seed, err := store.OpenSecret(masterKey, sealed, keyAAD)
	if err != nil {
		return nil, fmt.Errorf("open %s: %w", KeyFileName, err)
	}
	if len(seed) != ed25519.SeedSize {
		return nil, fmt.Errorf("open %s: unexpected seed length %d", KeyFileName, len(seed))
	}
	return newKey(ed25519.NewKeyFromSeed(seed)), nil
}

// installNew writes data to a temporary file, flushes it to disk and links it
// to path, so path either does not exist or holds the complete key: a crash
// never leaves a truncated key file. It fails with os.ErrExist when path
// already exists and never overwrites it.
func installNew(dir, path string, data []byte) error {
	tmp, err := os.CreateTemp(dir, KeyFileName+".tmp-*")
	if err != nil {
		return fmt.Errorf("create %s: %w", KeyFileName, err)
	}
	tmpName := tmp.Name()
	defer os.Remove(tmpName)
	if err := tmp.Chmod(0o600); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("chmod %s: %w", KeyFileName, err)
	}
	if _, err := tmp.Write(data); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("write %s: %w", KeyFileName, err)
	}
	if err := tmp.Sync(); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("sync %s: %w", KeyFileName, err)
	}
	if err := tmp.Close(); err != nil {
		return fmt.Errorf("close %s: %w", KeyFileName, err)
	}
	if err := os.Link(tmpName, path); err != nil {
		if errors.Is(err, os.ErrExist) {
			return err
		}
		// Hard links unsupported (some network or FAT file systems): rename,
		// which is still atomic, after checking the key is not there yet.
		if _, statErr := os.Stat(path); statErr == nil {
			return os.ErrExist
		}
		if err := os.Rename(tmpName, path); err != nil {
			return fmt.Errorf("install %s: %w", KeyFileName, err)
		}
	}
	return nil
}

// ParsePublicKeyPEM parses the PKIX "PUBLIC KEY" PEM of an Ed25519 key, as
// exported by GET /api/settings/archive/public-key.
func ParsePublicKeyPEM(data []byte) (ed25519.PublicKey, error) {
	block, _ := pem.Decode(data)
	if block == nil || block.Type != "PUBLIC KEY" {
		return nil, errors.New("not a PUBLIC KEY PEM block")
	}
	pub, err := x509.ParsePKIXPublicKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("parse public key: %w", err)
	}
	ed, ok := pub.(ed25519.PublicKey)
	if !ok {
		return nil, errors.New("public key is not an Ed25519 key")
	}
	return ed, nil
}
