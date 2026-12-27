package update

import (
	"crypto/ed25519"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
)

// nextKeyFile is the persistence file under Checker.TrustDir holding the last
// accepted signed next_key.
const nextKeyFile = "next-key.json"

type trustedKey struct {
	pub ed25519.PublicKey
	id  string
}

var (
	trustedNextKeysMu sync.RWMutex
	trustedNextKeys   = map[string]NextKey{}
)

func trustIdentity(pub ed25519.PublicKey, keyID string) string {
	return keyID + "|" + string(pub)
}

func cloneNextKey(n *NextKey) *NextKey {
	if n == nil {
		return nil
	}
	c := *n
	return &c
}

func loadPersistedNextKey(dir string) *NextKey {
	if strings.TrimSpace(dir) == "" {
		return nil
	}
	raw, err := os.ReadFile(filepath.Join(dir, nextKeyFile))
	if err != nil {
		return nil
	}
	var n NextKey
	if err := json.Unmarshal(raw, &n); err != nil {
		return nil
	}
	if err := n.Validate(); err != nil {
		return nil
	}
	return &n
}

func trustedNextKeysFor(pub ed25519.PublicKey, keyID string, dir string) []NextKey {
	identity := trustIdentity(pub, keyID)
	var keys []NextKey
	seen := map[string]bool{}
	add := func(n *NextKey) {
		if n == nil || n.Validate() != nil {
			return
		}
		if seen[n.KeyID] {
			return
		}
		seen[n.KeyID] = true
		keys = append(keys, *n)
	}
	trustedNextKeysMu.RLock()
	inMemory, ok := trustedNextKeys[identity]
	trustedNextKeysMu.RUnlock()
	if ok {
		add(&inMemory)
	}
	add(loadPersistedNextKey(dir))
	return keys
}

func persistTrustedNextKey(pub ed25519.PublicKey, keyID, dir string, next *NextKey) error {
	if next == nil {
		return nil
	}
	normalized, err := next.Normalize()
	if err != nil {
		return err
	}
	identity := trustIdentity(pub, keyID)
	trustedNextKeysMu.Lock()
	trustedNextKeys[identity] = normalized
	trustedNextKeysMu.Unlock()
	if strings.TrimSpace(dir) == "" {
		return nil
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return fmt.Errorf("persist next key: create trust dir: %w", err)
	}
	raw, err := json.Marshal(normalized)
	if err != nil {
		return fmt.Errorf("persist next key: encode: %w", err)
	}
	tmp, err := os.CreateTemp(dir, ".next-key-*")
	if err != nil {
		return fmt.Errorf("persist next key: create temp: %w", err)
	}
	tmpName := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpName)
		}
	}()
	if err := tmp.Chmod(0o600); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("persist next key: mode: %w", err)
	}
	if _, err := tmp.Write(raw); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("persist next key: write: %w", err)
	}
	if err := tmp.Sync(); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("persist next key: sync: %w", err)
	}
	if err := tmp.Close(); err != nil {
		return fmt.Errorf("persist next key: close: %w", err)
	}
	if err := os.Rename(tmpName, filepath.Join(dir, nextKeyFile)); err != nil {
		return fmt.Errorf("persist next key: rename: %w", err)
	}
	cleanup = false
	return nil
}

func trustedKeys(pub ed25519.PublicKey, keyID string, dir string) []trustedKey {
	keys := []trustedKey{{pub: pub, id: keyID}}
	for _, n := range trustedNextKeysFor(pub, keyID, dir) {
		pk, err := n.DecodePublicKey()
		if err != nil {
			continue
		}
		keys = append(keys, trustedKey{pub: pk, id: strings.TrimSpace(n.KeyID)})
	}
	return keys
}

func verifyEnvelopeWithKeys(keys []trustedKey, payload []byte, env Envelope) error {
	var lastErr error
	for _, k := range keys {
		if env.KeyID != k.id {
			continue
		}
		if err := Verify(k.pub, k.id, payload, env); err != nil {
			lastErr = err
			continue
		}
		return nil
	}
	if lastErr != nil {
		return lastErr
	}
	return fmt.Errorf("update verify: unknown key_id %q, want %q", env.KeyID, keys[0].id)
}

func verifyArtifactWithKeys(sig ArtifactSignature, keys []trustedKey) error {
	var lastErr error
	for _, k := range keys {
		if sig.KeyID != k.id {
			continue
		}
		if err := sig.Verify(k.pub, k.id); err != nil {
			lastErr = err
			continue
		}
		return nil
	}
	if lastErr != nil {
		return lastErr
	}
	return fmt.Errorf("update signature: unknown key_id %q, want %q", sig.KeyID, keys[0].id)
}
