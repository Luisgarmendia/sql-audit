package config

import (
	"bytes"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"runtime"
	"strings"
)

const (
	masterKeyEnv       = "CONTROLD_MASTER_KEY"
	masterKeyFile      = "master.key"
	masterKeyDPAPIFile = "master.key.dpapi"
	masterKeyLen       = 32
)

// protector binds a key blob to the local machine. It is nil where the
// platform offers no such facility (the key then lives in a 0600 plain file).
type protector interface {
	Protect(plain, entropy []byte) ([]byte, error)
	Unprotect(blob, entropy []byte) ([]byte, error)
}

// ErrMasterKeyBound is returned when the protected key file exists but cannot
// be unprotected, typically because the data directory was copied from another
// machine or moved to another path.
var ErrMasterKeyBound = errors.New("master key file cannot be unprotected")

const entropyPrefix = "sqlaudit-controld-master-key-v1|"

// entropyFor returns the DPAPI entropy: a fixed application tag plus the
// normalized data directory path, so a copied file is useless elsewhere.
func entropyFor(dataDir string) []byte {
	p := dataDir
	if abs, err := filepath.Abs(dataDir); err == nil {
		p = abs
	}
	p = filepath.Clean(p)
	if runtime.GOOS == "windows" {
		p = strings.ToLower(p)
	}
	return []byte(entropyPrefix + p)
}

// MasterKey returns the 32-byte key that protects the CA private key at rest.
//
// Source order: CONTROLD_MASTER_KEY (base64, 32 bytes); on Windows the
// DPAPI-protected master.key.dpapi in dataDir; else the plain master.key
// (on Windows it is migrated to master.key.dpapi and deleted); else a new
// random key is generated (Windows: only the .dpapi form is written; elsewhere
// a 0600 master.key), logging a one-time warning. The key itself is never
// logged. For real deployments prefer the environment variable (or a secret
// manager feeding it).
func MasterKey(dataDir string, getenv func(string) string, log *slog.Logger) ([]byte, error) {
	return masterKey(dataDir, getenv, log, platformProtector())
}

func masterKey(dataDir string, getenv func(string) string, log *slog.Logger, prot protector) ([]byte, error) {
	if v := strings.TrimSpace(getenv(masterKeyEnv)); v != "" {
		k, err := decodeKey(v)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", masterKeyEnv, err)
		}
		return k, nil
	}
	path := filepath.Join(dataDir, masterKeyFile)
	dpapiPath := filepath.Join(dataDir, masterKeyDPAPIFile)

	if prot != nil {
		blob, err := os.ReadFile(dpapiPath)
		if err == nil {
			plain, err := prot.Unprotect(blob, entropyFor(dataDir))
			if err != nil {
				return nil, fmt.Errorf("%w: %s is bound to the machine and data directory that created it (%v); "+
					"restore the data directory from a backup or set %s to the original key; no new key is generated "+
					"because that would orphan the CA key and stored secrets", ErrMasterKeyBound, dpapiPath, err, masterKeyEnv)
			}
			defer clear(plain)
			if len(plain) != masterKeyLen {
				return nil, fmt.Errorf("key file %s: must hold %d bytes, got %d", dpapiPath, masterKeyLen, len(plain))
			}
			removeLegacyPlainKey(path, log)
			return append([]byte(nil), plain...), nil
		}
		if !errors.Is(err, os.ErrNotExist) {
			return nil, fmt.Errorf("read key file: %w", err)
		}
	}

	data, err := os.ReadFile(path)
	if err == nil {
		k, err := decodeKey(strings.TrimSpace(string(data)))
		if err != nil {
			return nil, fmt.Errorf("key file %s: %w", path, err)
		}
		if prot != nil {
			if err := writeProtected(dataDir, dataDir, k, prot); err != nil {
				return nil, fmt.Errorf("migrate master key to %s: %w", masterKeyDPAPIFile, err)
			}
			if err := os.Remove(path); err != nil {
				return nil, fmt.Errorf("remove plain key file after migration: %w", err)
			}
			log.Info("migrated the master key to a DPAPI-protected file and removed the plain key file",
				"key_file", dpapiPath)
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
	stored := path
	if prot != nil {
		stored = dpapiPath
		err = writeProtected(dataDir, dataDir, k, prot)
	} else {
		err = writePlain(path, k)
	}
	if err != nil {
		return nil, fmt.Errorf("store master key: %w", err)
	}
	log.Warn("generated a new master key and stored it in the data directory; "+
		"set "+masterKeyEnv+" to keep the key out of the data directory",
		"key_file", stored)
	return k, nil
}

// writePlain creates path exclusively with mode 0600.
func writePlain(path string, k []byte) error {
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return fmt.Errorf("create key file: %w", err)
	}
	_, werr := f.WriteString(base64.StdEncoding.EncodeToString(k) + "\n")
	if werr == nil {
		werr = f.Sync()
	}
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	if werr != nil {
		_ = os.Remove(path) // never leave a truncated key behind
		return fmt.Errorf("write key file: %w", werr)
	}
	return nil
}

// writeProtected atomically writes the protected key file and verifies that
// it unprotects back to k before returning.
func writeProtected(dir, finalDataDir string, k []byte, prot protector) error {
	entropy := entropyFor(finalDataDir)
	blob, err := prot.Protect(k, entropy)
	if err != nil {
		return fmt.Errorf("protect key: %w", err)
	}
	final := filepath.Join(dir, masterKeyDPAPIFile)
	tmp := final + ".tmp"
	_ = os.Remove(tmp)
	f, err := os.OpenFile(tmp, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return fmt.Errorf("create key file: %w", err)
	}
	_, werr := f.Write(blob)
	if serr := f.Sync(); werr == nil {
		werr = serr
	}
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	if werr == nil {
		werr = os.Rename(tmp, final)
	}
	if werr != nil {
		_ = os.Remove(tmp)
		return fmt.Errorf("write key file: %w", werr)
	}
	back, err := os.ReadFile(final)
	if err != nil {
		return fmt.Errorf("verify key file: %w", err)
	}
	plain, err := prot.Unprotect(back, entropy)
	if err != nil {
		return fmt.Errorf("verify key file: %w", err)
	}
	defer clear(plain)
	if !bytes.Equal(plain, k) {
		return errors.New("verify key file: unprotected key differs from the original")
	}
	return nil
}

// ReadMasterKeyFile returns the data directory's key file content in the
// plain key-file format (base64 + newline), whichever form it is stored in,
// for inclusion in an encrypted backup. The error wraps os.ErrNotExist when
// there is no key file (e.g. the key comes from the environment).
func ReadMasterKeyFile(dataDir string) ([]byte, error) {
	return readMasterKeyFile(dataDir, platformProtector())
}

func readMasterKeyFile(dataDir string, prot protector) ([]byte, error) {
	if prot != nil {
		blob, err := os.ReadFile(filepath.Join(dataDir, masterKeyDPAPIFile))
		if err == nil {
			plain, err := prot.Unprotect(blob, entropyFor(dataDir))
			if err != nil {
				if ValidateMasterKeyContent([]byte(os.Getenv(masterKeyEnv))) == nil {
					return os.ReadFile(filepath.Join(dataDir, masterKeyFile))
				}
				return nil, fmt.Errorf("%w: %v", ErrMasterKeyBound, err)
			}
			defer clear(plain)
			return []byte(base64.StdEncoding.EncodeToString(plain) + "\n"), nil
		}
		if !errors.Is(err, os.ErrNotExist) {
			return nil, err
		}
	}
	return os.ReadFile(filepath.Join(dataDir, masterKeyFile))
}

// ValidateMasterKeyContent checks that content is a well-formed key file.
func ValidateMasterKeyContent(content []byte) error {
	k, err := decodeKey(strings.TrimSpace(string(content)))
	clear(k)
	if err != nil {
		return fmt.Errorf("backup master key: %w", err)
	}
	return nil
}

// InstallMasterKey stores a key restored from a backup (content in the plain
// key-file format) in dataDir: protected as master.key.dpapi where the
// platform supports it, else a 0600 master.key. A stale file of the other form
// is removed.
func InstallMasterKey(dataDir string, content []byte) error {
	return installMasterKeyAt(dataDir, dataDir, content, platformProtector())
}

// InstallMasterKeyAt installs into dir, binding DPAPI entropy to finalDataDir.
func InstallMasterKeyAt(dir, finalDataDir string, content []byte) error {
	return installMasterKeyAt(dir, finalDataDir, content, platformProtector())
}

func installMasterKey(dataDir string, content []byte, prot protector) error {
	return installMasterKeyAt(dataDir, dataDir, content, prot)
}

func installMasterKeyAt(dir, finalDataDir string, content []byte, prot protector) error {
	k, err := decodeKey(strings.TrimSpace(string(content)))
	if err != nil {
		return fmt.Errorf("backup master key: %w", err)
	}
	defer clear(k)
	path := filepath.Join(dir, masterKeyFile)
	if prot == nil {
		if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("remove stale key file: %w", err)
		}
		return writePlain(path, k)
	}
	if err := writeProtected(dir, finalDataDir, k, prot); err != nil {
		return err
	}
	removeLegacyPlainKey(path, slog.Default())
	return nil
}

// removeLegacyPlainKey deletes a stale plain master.key left next to a protected key.
func removeLegacyPlainKey(path string, log *slog.Logger) {
	if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
		log.Warn("could not remove stale plain master key file", "key_file", path, "error", err)
	}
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
