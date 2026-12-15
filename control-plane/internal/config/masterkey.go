package config

import (
	"crypto/rand"
	"encoding/base64"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
)

const (
	masterKeyEnv  = "CONTROLD_MASTER_KEY"
	masterKeyFile = "master.key"
	masterKeyLen  = 32
)

// MasterKey returns the 32-byte key that protects the CA private key at rest.
//
// Source order: CONTROLD_MASTER_KEY (base64, 32 bytes); else the key file in
// dataDir; else a new random key is generated and written to that file with
// mode 0600, logging a one-time warning. The key itself is never logged. For
// real deployments prefer the environment variable (or a secret manager
// feeding it): a key file next to the encrypted CA key only protects against
// partial disclosure (e.g. a copied CA key file).
func MasterKey(dataDir string, getenv func(string) string, log *slog.Logger) ([]byte, error) {
	if v := strings.TrimSpace(getenv(masterKeyEnv)); v != "" {
		k, err := decodeKey(v)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", masterKeyEnv, err)
		}
		return k, nil
	}
	path := filepath.Join(dataDir, masterKeyFile)
	data, err := os.ReadFile(path)
	if err == nil {
		k, err := decodeKey(strings.TrimSpace(string(data)))
		if err != nil {
			return nil, fmt.Errorf("key file %s: %w", path, err)
		}
		return k, nil
	}
	if !errors.Is(err, os.ErrNotExist) {
		return nil, fmt.Errorf("read key file: %w", err)
	}

	k := make([]byte, masterKeyLen)
	if _, err := rand.Read(k); err != nil {
		return nil, fmt.Errorf("generate master key: %w", err)
	}
	if err := os.MkdirAll(dataDir, 0o700); err != nil {
		return nil, fmt.Errorf("create data dir: %w", err)
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return nil, fmt.Errorf("create key file: %w", err)
	}
	_, werr := f.WriteString(base64.StdEncoding.EncodeToString(k) + "\n")
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	if werr != nil {
		_ = os.Remove(path) // never leave a truncated key behind
		return nil, fmt.Errorf("write key file: %w", werr)
	}
	log.Warn("generated a new master key and stored it in the data directory; "+
		"set "+masterKeyEnv+" to keep the key out of the data directory",
		"key_file", path)
	return k, nil
}

func decodeKey(s string) ([]byte, error) {
	k, err := base64.StdEncoding.DecodeString(s)
	if err != nil {
		return nil, errors.New("not valid base64")
	}
	if len(k) != masterKeyLen {
		return nil, fmt.Errorf("must decode to %d bytes, got %d", masterKeyLen, len(k))
	}
	return k, nil
}
