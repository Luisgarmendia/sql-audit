package main

import (
	"archive/zip"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/backup"
	"github.com/sqlaudit/control-plane/internal/config"
	"github.com/sqlaudit/control-plane/internal/store"
)

func testManifestFor(files map[string][]byte) backupManifest {
	m := backupManifest{
		Version:   "1.2.3",
		CreatedAt: "2026-03-10T12:00:00Z",
		Files:     make(map[string]backupManifestFile, len(files)),
	}
	for name, data := range files {
		sum := sha256.Sum256(data)
		m.Files[name] = backupManifestFile{Size: int64(len(data)), SHA256: hex.EncodeToString(sum[:])}
	}
	return m
}

func writeTestZip(t *testing.T, entries map[string][]byte, manifest backupManifest) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "backup.zip")
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	zw := zip.NewWriter(f)
	for name, data := range entries {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(data); err != nil {
			t.Fatal(err)
		}
	}
	if manifest.Files != nil || manifest.Version != "" || manifest.CreatedAt != "" {
		manifestData, err := json.Marshal(manifest)
		if err != nil {
			t.Fatal(err)
		}
		w, err := zw.Create(backupManifestEntry)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(manifestData); err != nil {
			t.Fatal(err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestBackupAllowListAndZipSlip(t *testing.T) {
	allowed := []string{"controld.db", "ca.crt", "ca.key.enc", "master.key", "archive-signing.key.enc", "manifest.json"}
	for _, name := range allowed {
		if !isAllowedBackupEntry(name) {
			t.Errorf("isAllowedBackupEntry(%q) = false, want true", name)
		}
		if err := validateBackupEntryName(name); err != nil {
			t.Errorf("validateBackupEntryName(%q) = %v, want nil", name, err)
		}
	}
	rejected := []string{
		"", ".", "..", "../evil.txt", "..\\evil.txt", "/etc/passwd",
		`C:\Windows\evil.txt`, "sub/controld.db", "sub\\ca.crt", "evil.txt", "CA.CRT", "./ca.crt",
	}
	for _, name := range rejected {
		if isAllowedBackupEntry(name) {
			t.Errorf("isAllowedBackupEntry(%q) = true, want false", name)
		}
		if err := validateBackupEntryName(name); err == nil {
			t.Errorf("validateBackupEntryName(%q) = nil, want error", name)
		}
	}
}

// testMasterKeyB64 is a well-formed key file (32 bytes of 0x07 + newline).
const testMasterKeyB64 = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=\n"

func TestRestoreRejectsMalformedMasterKeyWithoutTouchingTarget(t *testing.T) {
	files := map[string][]byte{"controld.db": []byte("db"), "master.key": []byte("garbage")}
	target := filepath.Join(t.TempDir(), "restored")
	_, err := restoreEntries(files, target, false)
	if err == nil || !strings.Contains(err.Error(), "master key") {
		t.Fatalf("want master key error, got %v", err)
	}
	if _, err := os.Stat(target); err == nil {
		t.Fatal("target created despite invalid key")
	}
}

func TestParseAndVerifyBackupManifest(t *testing.T) {
	files := map[string][]byte{
		"controld.db": []byte("sqlite-bytes"),
		"ca.crt":      []byte("CA-PEM"),
		"ca.key.enc":  []byte("ENCRYPTED"),
		"master.key":  []byte("MASTER"),
	}
	m := testManifestFor(files)
	data, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	parsed, err := parseBackupManifest(data)
	if err != nil {
		t.Fatalf("parse valid manifest: %v", err)
	}
	if parsed.Version != m.Version || parsed.CreatedAt != m.CreatedAt || len(parsed.Files) != len(files) {
		t.Fatalf("parsed = %+v", parsed)
	}
	if err := verifyBackupManifest(parsed, files); err != nil {
		t.Fatalf("verify valid manifest: %v", err)
	}

	badJSON := []struct {
		name string
		data []byte
	}{
		{"invalid json", []byte("{")},
		{"missing version", mustJSON(t, backupManifest{Version: "", CreatedAt: "2026-03-10T12:00:00Z", Files: m.Files})},
		{"bad created_at", mustJSON(t, backupManifest{Version: "1", CreatedAt: "not-a-time", Files: m.Files})},
		{"missing files", []byte(`{"version":"1","created_at":"2026-03-10T12:00:00Z"}`)},
		{"lists manifest itself", mustJSON(t, backupManifest{Version: "1", CreatedAt: "2026-03-10T12:00:00Z", Files: map[string]backupManifestFile{
			"manifest.json": {Size: 1, SHA256: strings.Repeat("0", 64)},
		}})},
		{"lists unknown file", mustJSON(t, backupManifest{Version: "1", CreatedAt: "2026-03-10T12:00:00Z", Files: map[string]backupManifestFile{
			"evil.txt": {Size: 1, SHA256: strings.Repeat("0", 64)},
		}})},
	}
	for _, tc := range badJSON {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := parseBackupManifest(tc.data); err == nil {
				t.Fatalf("parseBackupManifest succeeded, want error")
			}
		})
	}

	t.Run("tampered content", func(t *testing.T) {
		tampered := map[string][]byte{}
		for k, v := range files {
			tampered[k] = append([]byte(nil), v...)
		}
		tampered["ca.crt"] = []byte("CA-PEX") // same size, different bytes
		err := verifyBackupManifest(parsed, tampered)
		if err == nil || !strings.Contains(err.Error(), "sha256") {
			t.Fatalf("verify tampered = %v, want sha256 mismatch", err)
		}
	})
	t.Run("size mismatch", func(t *testing.T) {
		tampered := map[string][]byte{}
		for k, v := range files {
			tampered[k] = append([]byte(nil), v...)
		}
		tampered["ca.crt"] = []byte("longer-ca-cert")
		if err := verifyBackupManifest(parsed, tampered); err == nil || !strings.Contains(err.Error(), "size") {
			t.Fatalf("verify wrong size = %v, want size mismatch", err)
		}
	})
	t.Run("missing entry", func(t *testing.T) {
		missing := map[string][]byte{}
		for k, v := range files {
			missing[k] = v
		}
		delete(missing, "master.key")
		if err := verifyBackupManifest(parsed, missing); err == nil || !strings.Contains(err.Error(), "master.key") {
			t.Fatalf("verify missing = %v, want missing entry error", err)
		}
	})
	t.Run("extra entry", func(t *testing.T) {
		extra := map[string][]byte{}
		for k, v := range files {
			extra[k] = v
		}
		extra["ca.crt"] = append([]byte(nil), files["ca.crt"]...)
		extra["evil.txt"] = []byte("evil")
		if err := verifyBackupManifest(parsed, extra); err == nil {
			t.Fatal("verify extra entry succeeded, want error")
		}
	})
}

func mustJSON(t *testing.T, v any) []byte {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestRestoreBackupRoundTripAndForce(t *testing.T) {
	ctx := context.Background()
	srcPath := filepath.Join(t.TempDir(), "src.db")
	st, err := store.Open(srcPath)
	if err != nil {
		t.Fatal(err)
	}
	now := "2026-03-10T12:00:00.000000000Z"
	if err := st.Insert(ctx, store.Event{
		ID: "restore-e1", OccurredAt: mustTime(t, now), ReceivedAt: mustTime(t, now),
		InstanceID: "i1", Engine: "sqlserver", Category: "dml", Action: "SELECT",
		Principal: "sa", Success: true, Severity: "info", SessionID: "s", SequenceNo: 1, Raw: "{}",
	}); err != nil {
		t.Fatal(err)
	}
	snapPath := filepath.Join(t.TempDir(), "snap.db")
	if err := st.SnapshotTo(snapPath); err != nil {
		t.Fatal(err)
	}
	if err := st.Close(); err != nil {
		t.Fatal(err)
	}
	dbBytes, err := os.ReadFile(snapPath)
	if err != nil {
		t.Fatal(err)
	}
	files := map[string][]byte{
		"controld.db": dbBytes,
		"ca.crt":      []byte("CA-CERT"),
		"ca.key.enc":  []byte("CA-KEY-ENC"),
		"master.key":  []byte(testMasterKeyB64),
	}
	zipPath := writeTestZip(t, files, testManifestFor(files))

	target := filepath.Join(t.TempDir(), "restored")
	if err := restoreBackup(zipPath, target, false); err != nil {
		t.Fatalf("restore into empty dir: %v", err)
	}
	for name, want := range files {
		if name == "master.key" && runtime.GOOS == "windows" {
			// Restored protected for this machine; never as a plain file.
			if _, err := os.Stat(filepath.Join(target, name)); err == nil {
				t.Fatal("plain master.key restored on Windows")
			}
			if _, err := os.Stat(filepath.Join(target, "master.key.dpapi")); err != nil {
				t.Fatalf("master.key.dpapi not written: %v", err)
			}
			got, err := config.ReadMasterKeyFile(target)
			if err != nil || !bytes.Equal(got, want) {
				t.Fatalf("restored protected key differs: %v", err)
			}
			continue
		}
		got, err := os.ReadFile(filepath.Join(target, name))
		if err != nil {
			t.Fatalf("read restored %s: %v", name, err)
		}
		if !bytes.Equal(got, want) {
			t.Fatalf("restored %s differs", name)
		}
		if runtime.GOOS != "windows" {
			info, err := os.Stat(filepath.Join(target, name))
			if err != nil {
				t.Fatal(err)
			}
			if perm := info.Mode().Perm(); perm != 0o600 {
				t.Errorf("restored %s mode = %o, want 600", name, perm)
			}
		}
	}
	if _, err := os.Stat(filepath.Join(target, "manifest.json")); err != nil {
		t.Fatalf("manifest.json not restored: %v", err)
	}
	restored, err := store.Open(filepath.Join(target, "controld.db"))
	if err != nil {
		t.Fatalf("open restored db: %v", err)
	}
	_, total, err := restored.QueryEvents(ctx, store.EventFilter{Limit: store.MaxEventLimit})
	_ = restored.Close()
	if err != nil || total != 1 {
		t.Fatalf("restored db events = %d, err %v; want 1", total, err)
	}

	oldContent := []byte("OLD-DB")
	dbPath := filepath.Join(target, "controld.db")
	if err := os.WriteFile(dbPath, oldContent, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := restoreBackup(zipPath, target, false); err == nil || !strings.Contains(err.Error(), "force") {
		t.Fatalf("restore over existing db without force = %v, want force error", err)
	}
	if got, err := os.ReadFile(dbPath); err != nil || !bytes.Equal(got, oldContent) {
		t.Fatalf("refused restore changed db: %q %v", got, err)
	}
	if err := restoreBackup(zipPath, target, true); err != nil {
		t.Fatalf("restore with force: %v", err)
	}
	if got, err := os.ReadFile(dbPath); err != nil || !bytes.Equal(got, dbBytes) {
		t.Fatalf("forced restore did not write db: err %v", err)
	}

	// Refusal applies before writing any other file into a non-empty data dir.
	nonEmpty := t.TempDir()
	if err := os.WriteFile(filepath.Join(nonEmpty, "controld.db"), oldContent, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := restoreBackup(zipPath, nonEmpty, false); err == nil {
		t.Fatal("restore into non-empty dir without force succeeded")
	}
	if _, err := os.Stat(filepath.Join(nonEmpty, "ca.crt")); !os.IsNotExist(err) {
		t.Fatalf("refused restore wrote ca.crt: %v", err)
	}
}

func TestRestoreBackupRejectsUnknownZipSlipAndTampering(t *testing.T) {
	validFiles := map[string][]byte{
		"controld.db": []byte("DB"),
		"ca.crt":      []byte("CA"),
		"ca.key.enc":  []byte("KEY"),
	}
	t.Run("unknown entry", func(t *testing.T) {
		files := cloneFiles(validFiles)
		files["evil.txt"] = []byte("nope")
		zipPath := writeTestZip(t, files, testManifestFor(files))
		target := t.TempDir()
		if err := restoreBackup(zipPath, target, false); err == nil {
			t.Fatal("restore accepted unknown entry")
		}
		assertDirEmpty(t, target)
	})
	t.Run("zip slip", func(t *testing.T) {
		parent := t.TempDir()
		target := filepath.Join(parent, "target")
		files := cloneFiles(validFiles)
		files["../escape.txt"] = []byte("escape")
		zipPath := writeTestZip(t, files, testManifestFor(validFiles))
		if err := restoreBackup(zipPath, target, false); err == nil {
			t.Fatal("restore accepted zip-slip entry")
		}
		if _, err := os.Stat(filepath.Join(parent, "escape.txt")); !os.IsNotExist(err) {
			t.Fatalf("zip-slip wrote outside target: %v", err)
		}
		if entries, err := os.ReadDir(parent); err == nil && len(entries) != 0 {
			t.Fatalf("zip-slip left files behind: %v", entries)
		}
	})
	t.Run("tampered sha256", func(t *testing.T) {
		m := testManifestFor(validFiles)
		files := cloneFiles(validFiles)
		files["ca.crt"] = []byte("XX")
		zipPath := writeTestZip(t, files, m)
		target := t.TempDir()
		if err := restoreBackup(zipPath, target, false); err == nil {
			t.Fatal("restore accepted tampered entry")
		}
		assertDirEmpty(t, target)
	})
	t.Run("missing manifest", func(t *testing.T) {
		zipPath := writeTestZip(t, validFiles, backupManifest{})
		target := t.TempDir()
		if err := restoreBackup(zipPath, target, false); err == nil {
			t.Fatal("restore accepted zip without manifest")
		}
		assertDirEmpty(t, target)
	})
}

func cloneFiles(in map[string][]byte) map[string][]byte {
	out := make(map[string][]byte, len(in))
	for k, v := range in {
		out[k] = append([]byte(nil), v...)
	}
	return out
}

func assertDirEmpty(t *testing.T, dir string) {
	t.Helper()
	entries, err := os.ReadDir(dir)
	if err != nil {
		if os.IsNotExist(err) {
			return
		}
		t.Fatal(err)
	}
	if len(entries) != 0 {
		t.Fatalf("directory %s not empty: %v", dir, entries)
	}
}

func TestRestoreBackupCommandPrintsNextSteps(t *testing.T) {
	files := map[string][]byte{
		"controld.db": []byte("DB"),
		"ca.crt":      []byte("CA"),
		"ca.key.enc":  []byte("KEY"),
	}
	zipPath := writeTestZip(t, files, testManifestFor(files))
	target := filepath.Join(t.TempDir(), "restored")
	var out bytes.Buffer
	if err := restoreBackupCommand([]string{zipPath, "--data-dir", target}, &out); err != nil {
		t.Fatalf("restore command: %v", err)
	}
	text := strings.ToLower(out.String())
	if !strings.Contains(text, "start") && !strings.Contains(text, "restart") {
		t.Fatalf("output lacks next steps: %q", out.String())
	}
	if _, err := os.Stat(filepath.Join(target, "controld.db")); err != nil {
		t.Fatalf("restored db missing: %v", err)
	}
}

func TestRestoreBackupCommandEncrypted(t *testing.T) {
	files := map[string][]byte{
		"controld.db":             realDBBytes(t),
		"ca.crt":                  []byte("CA"),
		"ca.key.enc":              []byte("KEY"),
		"archive-signing.key.enc": []byte("SEALED"),
	}
	zipPath := writeTestZip(t, files, testManifestFor(files))
	zipBytes, err := os.ReadFile(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	const pass = "a long enough passphrase"
	enc, err := backup.Encrypt(zipBytes, pass)
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	encPath := filepath.Join(dir, "b.sqlbackup")
	if err := os.WriteFile(encPath, enc, 0o600); err != nil {
		t.Fatal(err)
	}
	goodFile := filepath.Join(dir, "pass.txt")
	badFile := filepath.Join(dir, "bad.txt")
	if err := os.WriteFile(goodFile, []byte(pass+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(badFile, []byte("wrong wrong wrong wrong"), 0o600); err != nil {
		t.Fatal(err)
	}

	t.Run("passphrase file restores without warning", func(t *testing.T) {
		target := filepath.Join(t.TempDir(), "restored")
		var out bytes.Buffer
		if err := restoreBackupCommand([]string{encPath, "--data-dir", target, "--passphrase-file", goodFile}, &out); err != nil {
			t.Fatalf("restore: %v", err)
		}
		got, err := os.ReadFile(filepath.Join(target, "ca.key.enc"))
		if err != nil || string(got) != "KEY" {
			t.Fatalf("restored ca.key.enc = %q, %v", got, err)
		}
		if strings.Contains(out.String(), "warning") || strings.Contains(out.String(), pass) {
			t.Fatalf("unexpected output %q", out.String())
		}
	})
	t.Run("env passphrase", func(t *testing.T) {
		t.Setenv("CONTROLD_BACKUP_PASSPHRASE", pass)
		target := filepath.Join(t.TempDir(), "restored")
		if err := restoreBackupCommand([]string{encPath, "--data-dir", target}, io.Discard); err != nil {
			t.Fatalf("restore: %v", err)
		}
	})
	t.Run("wrong passphrase writes nothing", func(t *testing.T) {
		target := filepath.Join(t.TempDir(), "restored")
		err := restoreBackupCommand([]string{encPath, "--data-dir", target, "--passphrase-file", badFile}, io.Discard)
		if !errors.Is(err, backup.ErrWrongPassphrase) {
			t.Fatalf("err = %v, want ErrWrongPassphrase", err)
		}
		if strings.Contains(err.Error(), "wrong wrong") {
			t.Fatal("error leaks passphrase")
		}
		if _, statErr := os.Stat(target); !errors.Is(statErr, os.ErrNotExist) {
			t.Fatalf("data dir created on failure: %v", statErr)
		}
	})
	t.Run("no passphrase source", func(t *testing.T) {
		t.Setenv("CONTROLD_BACKUP_PASSPHRASE", "")
		target := filepath.Join(t.TempDir(), "restored")
		if err := restoreBackupCommand([]string{encPath, "--data-dir", target}, io.Discard); err == nil {
			t.Fatal("expected error without a passphrase source")
		}
	})
}

func TestRestoreBackupCommandEncryptedV2MultiChunk(t *testing.T) {
	restoreKDF := backup.UseCheapKDFForTests()
	defer restoreKDF()
	restoreChunk := backup.UseChunkSizeForTests(64)
	defer restoreChunk()

	files := map[string][]byte{
		"controld.db":             realDBBytes(t),
		"ca.crt":                  []byte(strings.Repeat("CA-CERT-PEM", 20)),
		"ca.key.enc":              []byte("KEY"),
		"archive-signing.key.enc": []byte("SEALED"),
	}
	zipPath := writeTestZip(t, files, testManifestFor(files))
	const pass = "a long enough passphrase"
	dir := t.TempDir()
	encPath := filepath.Join(dir, "v2.sqlbackup")
	if err := backup.EncryptFile(zipPath, encPath, pass); err != nil {
		t.Fatalf("EncryptFile: %v", err)
	}
	goodFile := filepath.Join(dir, "pass.txt")
	badFile := filepath.Join(dir, "bad.txt")
	if err := os.WriteFile(goodFile, []byte(pass+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(badFile, []byte("wrong wrong wrong wrong"), 0o600); err != nil {
		t.Fatal(err)
	}

	t.Run("restores all entries without warning", func(t *testing.T) {
		target := filepath.Join(t.TempDir(), "restored")
		var out bytes.Buffer
		if err := restoreBackupCommand([]string{encPath, "--data-dir", target, "--passphrase-file", goodFile}, &out); err != nil {
			t.Fatalf("restore v2: %v", err)
		}
		if strings.Contains(out.String(), "warning") || strings.Contains(out.String(), pass) {
			t.Fatalf("unexpected output %q", out.String())
		}
		for name, want := range files {
			if name == "controld.db" {
				continue
			}
			got, err := os.ReadFile(filepath.Join(target, name))
			if err != nil || !bytes.Equal(got, want) {
				t.Fatalf("restored %s differs: %v", name, err)
			}
		}
		restored, err := store.Open(filepath.Join(target, "controld.db"))
		if err != nil {
			t.Fatalf("open restored db: %v", err)
		}
		if err := restored.Close(); err != nil {
			t.Fatalf("close restored db: %v", err)
		}
	})

	assertFailsWithoutTarget := func(t *testing.T, path, passFile string) {
		t.Helper()
		target := filepath.Join(t.TempDir(), "restored")
		err := restoreBackupCommand([]string{path, "--data-dir", target, "--passphrase-file", passFile}, io.Discard)
		if !errors.Is(err, backup.ErrWrongPassphrase) {
			t.Fatalf("err = %v, want ErrWrongPassphrase", err)
		}
		if _, statErr := os.Stat(target); !errors.Is(statErr, os.ErrNotExist) {
			t.Fatalf("data dir created on failure: %v", statErr)
		}
	}

	t.Run("wrong passphrase writes nothing", func(t *testing.T) {
		assertFailsWithoutTarget(t, encPath, badFile)
	})

	raw, err := os.ReadFile(encPath)
	if err != nil {
		t.Fatal(err)
	}
	t.Run("corrupted chunk writes nothing", func(t *testing.T) {
		bad := append([]byte(nil), raw...)
		bad[len(bad)-1] ^= 0x01
		path := filepath.Join(t.TempDir(), "corrupt.sqlbackup")
		if err := os.WriteFile(path, bad, 0o600); err != nil {
			t.Fatal(err)
		}
		assertFailsWithoutTarget(t, path, goodFile)
	})
	t.Run("truncated file writes nothing", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "truncated.sqlbackup")
		if err := os.WriteFile(path, raw[:len(raw)-1], 0o600); err != nil {
			t.Fatal(err)
		}
		assertFailsWithoutTarget(t, path, goodFile)
	})
	t.Run("trailing bytes write nothing", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "trailing.sqlbackup")
		if err := os.WriteFile(path, append(append([]byte(nil), raw...), 0x00), 0o600); err != nil {
			t.Fatal(err)
		}
		assertFailsWithoutTarget(t, path, goodFile)
	})
}

func TestRestoreBackupCommandLegacyZipWarns(t *testing.T) {
	files := map[string][]byte{"controld.db": []byte("DB"), "ca.crt": []byte("CA"), "ca.key.enc": []byte("KEY")}
	zipPath := writeTestZip(t, files, testManifestFor(files))
	var out bytes.Buffer
	if err := restoreBackupCommand([]string{zipPath, "--data-dir", filepath.Join(t.TempDir(), "r")}, &out); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(out.String(), "warning") || !strings.Contains(out.String(), "unencrypted") {
		t.Fatalf("missing unencrypted warning: %q", out.String())
	}
}

func TestRestoreBackupCommandLegacyZipRejectsPassphrase(t *testing.T) {
	files := map[string][]byte{"controld.db": []byte("DB"), "ca.crt": []byte("CA"), "ca.key.enc": []byte("KEY")}
	zipPath := writeTestZip(t, files, testManifestFor(files))
	passFile := filepath.Join(t.TempDir(), "pass.txt")
	if err := os.WriteFile(passFile, []byte("a long enough passphrase"), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		name string
		args func(target string) []string
		env  string
	}{
		{"passphrase file", func(target string) []string {
			return []string{zipPath, "--data-dir", target, "--passphrase-file", passFile}
		}, ""},
		{"env", func(target string) []string { return []string{zipPath, "--data-dir", target} }, "a long enough passphrase"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("CONTROLD_BACKUP_PASSPHRASE", tc.env)
			target := filepath.Join(t.TempDir(), "r")
			err := restoreBackupCommand(tc.args(target), io.Discard)
			if err == nil || !strings.Contains(err.Error(), "this backup is not encrypted; do not pass a passphrase") {
				t.Fatalf("err = %v, want not-encrypted error", err)
			}
			if _, statErr := os.Stat(target); !errors.Is(statErr, os.ErrNotExist) {
				t.Fatalf("data dir created on failure: %v", statErr)
			}
		})
	}
}

func TestRestoreEntriesIsAtomicAndMovesExistingAside(t *testing.T) {
	entries := map[string][]byte{"controld.db": []byte("NEW-DB"), "ca.crt": []byte("NEW-CA")}
	parent := t.TempDir()
	target := filepath.Join(parent, "data")
	if err := os.Mkdir(target, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(target, "controld.db"), []byte("OLD-DB"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(target, "extra.txt"), []byte("EXTRA"), 0o600); err != nil {
		t.Fatal(err)
	}

	t.Run("failure leaves original untouched and no staging", func(t *testing.T) {
		bad := map[string][]byte{"controld.db": []byte("NEW-DB"), "evil.txt": []byte("x")}
		if _, err := restoreEntries(bad, target, true); err == nil {
			t.Fatal("restore with a non-allow-listed entry succeeded")
		}
		if got, err := os.ReadFile(filepath.Join(target, "controld.db")); err != nil || string(got) != "OLD-DB" {
			t.Fatalf("original db = %q, %v", got, err)
		}
		left, _ := os.ReadDir(parent)
		if len(left) != 1 || left[0].Name() != "data" {
			t.Fatalf("parent dir = %v, want only data", left)
		}
	})

	t.Run("master key failure before swap leaves original untouched", func(t *testing.T) {
		old := installRestoredMasterKey
		installRestoredMasterKey = func(string, string, []byte) error { return errors.New("protect failed") }
		defer func() { installRestoredMasterKey = old }()
		files := map[string][]byte{"controld.db": []byte("NEW-DB"), "master.key": []byte(testMasterKeyB64)}
		moved, err := restoreEntries(files, target, true)
		if err == nil || moved != "" || !strings.Contains(err.Error(), "master key") {
			t.Fatalf("moved = %q, err = %v; want no move and master key error", moved, err)
		}
		if got, err := os.ReadFile(filepath.Join(target, "controld.db")); err != nil || string(got) != "OLD-DB" {
			t.Fatalf("target db = %q, %v; want untouched OLD-DB", got, err)
		}
		if left, _ := os.ReadDir(parent); len(left) != 1 || left[0].Name() != "data" {
			t.Fatalf("parent dir = %v, want only data", left)
		}
	})

	t.Run("success moves the old directory aside", func(t *testing.T) {
		moved, err := restoreEntries(entries, target, true)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.HasPrefix(filepath.Base(moved), "data.pre-restore-") || filepath.Dir(moved) != parent {
			t.Fatalf("moved = %q", moved)
		}
		if got, _ := os.ReadFile(filepath.Join(moved, "controld.db")); string(got) != "OLD-DB" {
			t.Fatalf("moved db = %q", got)
		}
		if got, _ := os.ReadFile(filepath.Join(moved, "extra.txt")); string(got) != "EXTRA" {
			t.Fatalf("moved extra = %q", got)
		}
		if got, _ := os.ReadFile(filepath.Join(target, "controld.db")); string(got) != "NEW-DB" {
			t.Fatalf("restored db = %q", got)
		}
		if _, err := os.Stat(filepath.Join(target, "extra.txt")); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("old file leaked into restored dir: %v", err)
		}
		left, _ := os.ReadDir(parent)
		if len(left) != 2 {
			t.Fatalf("parent dir = %v, want data and the moved-aside dir only", left)
		}
	})

	t.Run("fresh destination moves nothing", func(t *testing.T) {
		fresh := filepath.Join(parent, "fresh")
		moved, err := restoreEntries(entries, fresh, false)
		if err != nil || moved != "" {
			t.Fatalf("moved = %q, err = %v", moved, err)
		}
		if got, _ := os.ReadFile(filepath.Join(fresh, "ca.crt")); string(got) != "NEW-CA" {
			t.Fatalf("restored ca.crt = %q", got)
		}
	})
}

func TestMain(m *testing.M) {
	// Cheap argon2 so tests do not derive a 64 MiB key every call.
	restore := backup.UseCheapKDFForTests()
	code := m.Run()
	restore()
	os.Exit(code)
}

func TestRestoreArchiveSigningKeyOptional(t *testing.T) {
	master := bytes.Repeat([]byte{5}, 32)
	srcDir := t.TempDir()
	key, err := archive.EnsureKey(srcDir, master)
	if err != nil {
		t.Fatal(err)
	}
	sealed, err := os.ReadFile(filepath.Join(srcDir, archive.KeyFileName))
	if err != nil {
		t.Fatal(err)
	}

	withKey := filepath.Join(t.TempDir(), "with")
	if _, err := restoreEntries(map[string][]byte{"controld.db": []byte("db"), archive.KeyFileName: sealed}, withKey, false); err != nil {
		t.Fatalf("restore with signing key: %v", err)
	}
	got, err := archive.EnsureKey(withKey, master)
	if err != nil || got.ID != key.ID {
		t.Fatalf("restored key = %v, %v; want the original key %s", got, err, key.ID)
	}

	// An older backup has no signing key: it restores, and the key is
	// generated on the next start (EnsureKey).
	without := filepath.Join(t.TempDir(), "without")
	if _, err := restoreEntries(map[string][]byte{"controld.db": []byte("db")}, without, false); err != nil {
		t.Fatalf("restore without signing key: %v", err)
	}
	if _, err := os.Stat(filepath.Join(without, archive.KeyFileName)); !os.IsNotExist(err) {
		t.Fatalf("signing key present after restoring an old backup: %v", err)
	}
	fresh, err := archive.EnsureKey(without, master)
	if err != nil || fresh.ID == "" || fresh.ID == key.ID {
		t.Fatalf("generated key = %v, %v", fresh, err)
	}
}

func TestRestoreBackupCommandWarnsWhenNoArchiveSigningKey(t *testing.T) {
	run := func(files map[string][]byte) string {
		zipPath := writeTestZip(t, files, testManifestFor(files))
		var out bytes.Buffer
		if err := restoreBackupCommand([]string{zipPath, "--data-dir", filepath.Join(t.TempDir(), "r")}, &out); err != nil {
			t.Fatal(err)
		}
		return out.String()
	}
	without := run(map[string][]byte{"controld.db": []byte("DB"), "ca.crt": []byte("CA"), "ca.key.enc": []byte("KEY")})
	if !strings.Contains(without, "no archive signing key") || !strings.Contains(without, "old public key") {
		t.Fatalf("missing signing key warning: %q", without)
	}
	with := run(map[string][]byte{"controld.db": []byte("DB"), "ca.crt": []byte("CA"), "ca.key.enc": []byte("KEY"), "archive-signing.key.enc": []byte("SEALED")})
	if strings.Contains(with, "no archive signing key") {
		t.Fatalf("warned although the key was restored: %q", with)
	}
}
