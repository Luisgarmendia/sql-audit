package config

import (
	"bytes"
	"encoding/base64"
	"errors"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// fakeProtector binds blobs to the entropy like DPAPI does, without the OS.
type fakeProtector struct{ failProtect bool }

func (f fakeProtector) Protect(plain, entropy []byte) ([]byte, error) {
	if f.failProtect {
		return nil, errors.New("protect failed")
	}
	return append(append([]byte("FAKE|"), entropy...), append([]byte("|"), plain...)...), nil
}

func (fakeProtector) Unprotect(blob, entropy []byte) ([]byte, error) {
	head := append(append([]byte("FAKE|"), entropy...), '|')
	if !bytes.HasPrefix(blob, head) {
		return nil, errors.New("not protected for this machine/entropy")
	}
	return append([]byte(nil), blob[len(head):]...), nil
}

var quiet = slog.New(slog.DiscardHandler)

func exists(t *testing.T, path string) bool {
	t.Helper()
	_, err := os.Stat(path)
	return err == nil
}

func TestProtectedGenerateWritesOnlyProtectedFile(t *testing.T) {
	dir := t.TempDir()
	k, err := masterKey(dir, envOf(nil), quiet, fakeProtector{})
	if err != nil || len(k) != 32 {
		t.Fatalf("len %d, %v", len(k), err)
	}
	if exists(t, filepath.Join(dir, "master.key")) {
		t.Fatal("plain key written")
	}
	blob, err := os.ReadFile(filepath.Join(dir, "master.key.dpapi"))
	if err != nil || bytes.Contains(blob, []byte(base64.StdEncoding.EncodeToString(k))) {
		t.Fatalf("protected file missing or holds the base64 key: %v", err)
	}
	k2, err := masterKey(dir, envOf(nil), quiet, fakeProtector{})
	if err != nil || !bytes.Equal(k, k2) {
		t.Fatalf("reload differs: %v", err)
	}
	plain := filepath.Join(dir, "master.key")
	if err := os.WriteFile(plain, []byte("stale"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := masterKey(dir, envOf(nil), quiet, fakeProtector{}); err != nil || exists(t, plain) {
		t.Fatalf("stale plain key not removed on protected load: %v", err)
	}
}

func TestProtectedMigratesPlainAfterVerification(t *testing.T) {
	dir := t.TempDir()
	raw := bytes.Repeat([]byte{5}, 32)
	plain := filepath.Join(dir, "master.key")
	if err := os.WriteFile(plain, []byte(base64.StdEncoding.EncodeToString(raw)+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	got, err := masterKey(dir, envOf(nil), quiet, fakeProtector{})
	if err != nil || !bytes.Equal(got, raw) {
		t.Fatalf("got %x, %v", got, err)
	}
	if exists(t, plain) {
		t.Fatal("plain key not deleted after migration")
	}
	again, err := masterKey(dir, envOf(nil), quiet, fakeProtector{})
	if err != nil || !bytes.Equal(again, raw) {
		t.Fatalf("migrated key differs: %v", err)
	}
}

func TestProtectedMigrationFailureKeepsPlainFile(t *testing.T) {
	dir := t.TempDir()
	plain := filepath.Join(dir, "master.key")
	content := base64.StdEncoding.EncodeToString(bytes.Repeat([]byte{5}, 32)) + "\n"
	if err := os.WriteFile(plain, []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := masterKey(dir, envOf(nil), quiet, fakeProtector{failProtect: true}); err == nil {
		t.Fatal("expected migration error")
	}
	if b, err := os.ReadFile(plain); err != nil || string(b) != content {
		t.Fatalf("plain key must survive a failed migration: %v", err)
	}
	if exists(t, filepath.Join(dir, "master.key.dpapi")) {
		t.Fatal("partial protected file left behind")
	}
}

func TestProtectedUnprotectFailureErrorsWithoutNewKey(t *testing.T) {
	dir := t.TempDir()
	dpapi := filepath.Join(dir, "master.key.dpapi")
	if err := os.WriteFile(dpapi, []byte("blob from another machine"), 0o600); err != nil {
		t.Fatal(err)
	}
	_, err := masterKey(dir, envOf(nil), quiet, fakeProtector{})
	if !errors.Is(err, ErrMasterKeyBound) {
		t.Fatalf("want ErrMasterKeyBound, got %v", err)
	}
	for _, want := range []string{"machine", "backup", "CONTROLD_MASTER_KEY"} {
		if !strings.Contains(err.Error(), want) {
			t.Fatalf("error lacks %q: %v", want, err)
		}
	}
	if b, _ := os.ReadFile(dpapi); string(b) != "blob from another machine" {
		t.Fatal("protected file modified")
	}
	if exists(t, filepath.Join(dir, "master.key")) {
		t.Fatal("a new key was generated")
	}
}

func TestProtectedEnvWinsOverFiles(t *testing.T) {
	dir := t.TempDir()
	raw := bytes.Repeat([]byte{9}, 32)
	if err := os.WriteFile(filepath.Join(dir, "master.key.dpapi"), []byte("junk"), 0o600); err != nil {
		t.Fatal(err)
	}
	got, err := masterKey(dir, envOf(map[string]string{"CONTROLD_MASTER_KEY": base64.StdEncoding.EncodeToString(raw)}), quiet, fakeProtector{})
	if err != nil || !bytes.Equal(got, raw) {
		t.Fatalf("got %x, %v", got, err)
	}
}

func TestProtectedKeyFileMovedToOtherDirIsBound(t *testing.T) {
	a, b := t.TempDir(), t.TempDir()
	if _, err := masterKey(a, envOf(nil), quiet, fakeProtector{}); err != nil {
		t.Fatal(err)
	}
	blob, _ := os.ReadFile(filepath.Join(a, "master.key.dpapi"))
	if err := os.WriteFile(filepath.Join(b, "master.key.dpapi"), blob, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := masterKey(b, envOf(nil), quiet, fakeProtector{}); !errors.Is(err, ErrMasterKeyBound) {
		t.Fatalf("want ErrMasterKeyBound, got %v", err)
	}
}

func TestReadMasterKeyFileReturnsRawKeyNotProtectedBlob(t *testing.T) {
	dir := t.TempDir()
	k, err := masterKey(dir, envOf(nil), quiet, fakeProtector{})
	if err != nil {
		t.Fatal(err)
	}
	got, err := readMasterKeyFile(dir, fakeProtector{})
	if err != nil || string(got) != base64.StdEncoding.EncodeToString(k)+"\n" {
		t.Fatalf("got %q, %v", got, err)
	}
	if _, err := readMasterKeyFile(t.TempDir(), fakeProtector{}); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("want ErrNotExist, got %v", err)
	}
	foreign := t.TempDir()
	if err := os.WriteFile(filepath.Join(foreign, "master.key.dpapi"), []byte("junk"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := readMasterKeyFile(foreign, fakeProtector{}); !errors.Is(err, ErrMasterKeyBound) {
		t.Fatalf("without env want ErrMasterKeyBound, got %v", err)
	}
	t.Setenv("CONTROLD_MASTER_KEY", base64.StdEncoding.EncodeToString(k))
	if _, err := readMasterKeyFile(foreign, fakeProtector{}); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("with valid env want ErrNotExist, got %v", err)
	}
}

func TestInstallMasterKeyProtectedRemovesStalePlain(t *testing.T) {
	dir := t.TempDir()
	raw := bytes.Repeat([]byte{3}, 32)
	content := []byte(base64.StdEncoding.EncodeToString(raw) + "\n")
	if err := os.WriteFile(filepath.Join(dir, "master.key"), []byte("stale"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := installMasterKey(dir, content, fakeProtector{}); err != nil {
		t.Fatal(err)
	}
	if exists(t, filepath.Join(dir, "master.key")) {
		t.Fatal("stale plain key not removed")
	}
	got, err := masterKey(dir, envOf(nil), quiet, fakeProtector{})
	if err != nil || !bytes.Equal(got, raw) {
		t.Fatalf("got %x, %v", got, err)
	}
}

func TestInstallMasterKeyPlainWhenUnsupported(t *testing.T) {
	dir := t.TempDir()
	content := []byte(base64.StdEncoding.EncodeToString(bytes.Repeat([]byte{3}, 32)) + "\n")
	if err := installMasterKey(dir, content, nil); err != nil {
		t.Fatal(err)
	}
	if b, err := os.ReadFile(filepath.Join(dir, "master.key")); err != nil || !bytes.Equal(b, content) {
		t.Fatalf("plain key not written: %v", err)
	}
	if exists(t, filepath.Join(dir, "master.key.dpapi")) {
		t.Fatal("protected file written without a protector")
	}
	if err := installMasterKey(t.TempDir(), []byte("garbage"), nil); err == nil {
		t.Fatal("malformed key accepted")
	}
}
