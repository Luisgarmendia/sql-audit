package main

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"golang.org/x/term"

	"github.com/sqlaudit/control-plane/internal/backup"
)

const (
	backupDBEntry        = "controld.db"
	backupCAEntry        = "ca.crt"
	backupCAKeyEntry     = "ca.key.enc"
	backupMasterKeyEntry = "master.key"
	backupManifestEntry  = "manifest.json"
)

var backupAllowedEntries = map[string]struct{}{
	backupDBEntry:        {},
	backupCAEntry:        {},
	backupCAKeyEntry:     {},
	backupMasterKeyEntry: {},
	backupManifestEntry:  {},
}

type backupManifest struct {
	Version   string                        `json:"version"`
	CreatedAt string                        `json:"created_at"`
	Files     map[string]backupManifestFile `json:"files"`
}

type backupManifestFile struct {
	Size   int64  `json:"size"`
	SHA256 string `json:"sha256"`
}

func isAllowedBackupEntry(name string) bool {
	_, ok := backupAllowedEntries[name]
	return ok
}

// validateBackupEntryName accepts only exact allow-listed file names and
// rejects separators and traversal components.
func validateBackupEntryName(name string) error {
	if name == "" {
		return errors.New("backup entry name must not be empty")
	}
	if name == "." || name == ".." || strings.Contains(name, "..") ||
		strings.ContainsAny(name, `/\`) || filepath.IsAbs(name) {
		return fmt.Errorf("backup entry %q is not allowed: path traversal", name)
	}
	if !isAllowedBackupEntry(name) {
		return fmt.Errorf("backup entry %q is not in the allow-list", name)
	}
	return nil
}

func parseBackupManifest(data []byte) (backupManifest, error) {
	var m backupManifest
	if err := json.Unmarshal(data, &m); err != nil {
		return backupManifest{}, fmt.Errorf("parse manifest: %w", err)
	}
	if strings.TrimSpace(m.Version) == "" {
		return backupManifest{}, errors.New("manifest: version is required")
	}
	if _, err := time.Parse(time.RFC3339, m.CreatedAt); err != nil {
		return backupManifest{}, fmt.Errorf("manifest: created_at must be RFC3339: %w", err)
	}
	if m.Files == nil {
		return backupManifest{}, errors.New("manifest: files is required")
	}
	for name, f := range m.Files {
		if err := validateBackupEntryName(name); err != nil {
			return backupManifest{}, fmt.Errorf("manifest: %w", err)
		}
		if name == backupManifestEntry {
			return backupManifest{}, errors.New("manifest: must not list manifest.json")
		}
		if f.Size < 0 {
			return backupManifest{}, fmt.Errorf("manifest: %s size must be non-negative", name)
		}
		if len(f.SHA256) != sha256.Size*2 {
			return backupManifest{}, fmt.Errorf("manifest: %s sha256 must be 64 hex characters", name)
		}
		if _, err := hex.DecodeString(f.SHA256); err != nil {
			return backupManifest{}, fmt.Errorf("manifest: %s sha256 is not valid hex: %w", name, err)
		}
	}
	return m, nil
}

func verifyBackupManifest(m backupManifest, files map[string][]byte) error {
	for name, f := range m.Files {
		data, ok := files[name]
		if !ok {
			return fmt.Errorf("backup is missing %s listed in manifest", name)
		}
		if int64(len(data)) != f.Size {
			return fmt.Errorf("backup entry %s size %d does not match manifest size %d", name, len(data), f.Size)
		}
		sum := sha256.Sum256(data)
		if !strings.EqualFold(hex.EncodeToString(sum[:]), f.SHA256) {
			return fmt.Errorf("backup entry %s sha256 mismatch", name)
		}
	}
	for name := range files {
		if err := validateBackupEntryName(name); err != nil {
			return err
		}
		if name == backupManifestEntry {
			continue
		}
		if _, ok := m.Files[name]; !ok {
			return fmt.Errorf("backup entry %s is not listed in manifest", name)
		}
	}
	return nil
}

func readBackupZip(zipPath string) (map[string][]byte, error) {
	data, err := os.ReadFile(zipPath)
	if err != nil {
		return nil, fmt.Errorf("read backup: %w", err)
	}
	return readBackupZipBytes(data)
}

func readBackupZipBytes(data []byte) (map[string][]byte, error) {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return nil, fmt.Errorf("open backup zip: %w", err)
	}
	entries := make(map[string][]byte)
	seen := make(map[string]bool)
	var manifestData []byte
	for _, f := range zr.File {
		if f.FileInfo().IsDir() || f.Mode()&os.ModeSymlink != 0 {
			return nil, fmt.Errorf("backup entry %q is not a regular file", f.Name)
		}
		if err := validateBackupEntryName(f.Name); err != nil {
			return nil, err
		}
		if seen[f.Name] {
			return nil, fmt.Errorf("backup entry %q appears more than once", f.Name)
		}
		seen[f.Name] = true
		rc, err := f.Open()
		if err != nil {
			return nil, fmt.Errorf("open backup entry %s: %w", f.Name, err)
		}
		data, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			return nil, fmt.Errorf("read backup entry %s: %w", f.Name, err)
		}
		if f.Name == backupManifestEntry {
			manifestData = data
		} else {
			entries[f.Name] = data
		}
	}
	if manifestData == nil {
		return nil, errors.New("backup zip is missing manifest.json")
	}
	manifest, err := parseBackupManifest(manifestData)
	if err != nil {
		return nil, err
	}
	if err := verifyBackupManifest(manifest, entries); err != nil {
		return nil, err
	}
	entries[backupManifestEntry] = manifestData
	return entries, nil
}

func restoreBackup(zipPath, dataDir string, force bool) error {
	if strings.TrimSpace(zipPath) == "" {
		return errors.New("backup zip path is required")
	}
	if strings.TrimSpace(dataDir) == "" {
		return errors.New("data directory is required")
	}
	entries, err := readBackupZip(zipPath)
	if err != nil {
		return err
	}
	return restoreEntries(entries, dataDir, force)
}

func restoreEntries(entries map[string][]byte, dataDir string, force bool) error {
	dbPath := filepath.Join(dataDir, backupDBEntry)
	if _, err := os.Stat(dbPath); err == nil {
		if !force {
			return fmt.Errorf("data directory %s already contains %s; use --force to overwrite", dataDir, backupDBEntry)
		}
	} else if !errors.Is(err, os.ErrNotExist) {
		return fmt.Errorf("check %s: %w", dbPath, err)
	}
	if err := os.MkdirAll(dataDir, 0o700); err != nil {
		return fmt.Errorf("create data directory: %w", err)
	}
	names := make([]string, 0, len(entries))
	for name := range entries {
		names = append(names, name)
	}
	sort.Strings(names)
	cleanDir := filepath.Clean(dataDir)
	for _, name := range names {
		if err := validateBackupEntryName(name); err != nil {
			return err
		}
		dest := filepath.Join(dataDir, name)
		if filepath.Dir(dest) != cleanDir {
			return fmt.Errorf("backup entry %q escapes data directory", name)
		}
		if err := os.WriteFile(dest, entries[name], 0o600); err != nil {
			return fmt.Errorf("write %s: %w", name, err)
		}
		if err := os.Chmod(dest, 0o600); err != nil {
			return fmt.Errorf("set permissions on %s: %w", name, err)
		}
	}
	return nil
}

func restoreBackupCommand(args []string, out io.Writer) error {
	fs := flag.NewFlagSet("restore-backup", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	defaultDataDir := os.Getenv("CONTROLD_DATA_DIR")
	if defaultDataDir == "" {
		defaultDataDir = "controld-data"
	}
	dataDir := fs.String("data-dir", defaultDataDir, "target data directory (env CONTROLD_DATA_DIR)")
	force := fs.Bool("force", false, "overwrite an existing database in the data directory")
	passFile := fs.String("passphrase-file", "", "file holding the passphrase of an encrypted .sqlbackup (env CONTROLD_BACKUP_PASSPHRASE; prompts on a terminal)")
	var zipPath string
	if len(args) > 0 && !strings.HasPrefix(args[0], "-") {
		zipPath = args[0]
		args = args[1:]
	}
	if err := fs.Parse(args); err != nil {
		return err
	}
	if zipPath == "" {
		switch fs.NArg() {
		case 0:
			return errors.New("backup zip path is required")
		case 1:
			zipPath = fs.Arg(0)
		default:
			return errors.New("expected a single backup zip path")
		}
	} else if fs.NArg() > 0 {
		return errors.New("unexpected extra arguments")
	}
	if strings.TrimSpace(*dataDir) == "" {
		return errors.New("data directory is required")
	}
	raw, err := os.ReadFile(zipPath)
	if err != nil {
		return fmt.Errorf("read backup: %w", err)
	}
	if backup.IsEncrypted(raw) {
		pass, err := backupPassphrase(*passFile, os.Getenv, os.Stdin, os.Stderr)
		if err != nil {
			return err
		}
		if raw, err = backup.Decrypt(raw, pass); err != nil {
			return err
		}
	} else {
		fmt.Fprintln(out, "warning: this backup is an unencrypted ZIP that contains the CA key and master.key; create new backups as encrypted .sqlbackup files")
	}
	entries, err := readBackupZipBytes(raw)
	if err != nil {
		return err
	}
	if err := restoreEntries(entries, *dataDir, *force); err != nil {
		return err
	}
	fmt.Fprintf(out, "backup restored to %s\nnext steps:\n  1. start the controld service, or restart it if it is already running\n", *dataDir)
	return nil
}

// backupPassphrase resolves the passphrase from --passphrase-file, the
// CONTROLD_BACKUP_PASSPHRASE env var, or a no-echo prompt on a terminal.
func backupPassphrase(file string, getenv func(string) string, stdin *os.File, prompt io.Writer) (string, error) {
	if file != "" {
		data, err := os.ReadFile(file)
		if err != nil {
			return "", fmt.Errorf("read passphrase file: %w", err)
		}
		return strings.TrimRight(string(data), "\r\n"), nil
	}
	if v := getenv("CONTROLD_BACKUP_PASSPHRASE"); v != "" {
		return v, nil
	}
	if stdin != nil && term.IsTerminal(int(stdin.Fd())) {
		fmt.Fprint(prompt, "backup passphrase: ")
		b, err := term.ReadPassword(int(stdin.Fd()))
		fmt.Fprintln(prompt)
		if err != nil {
			return "", fmt.Errorf("read passphrase: %w", err)
		}
		return string(b), nil
	}
	return "", errors.New("backup is encrypted: provide --passphrase-file, CONTROLD_BACKUP_PASSPHRASE, or run interactively")
}
