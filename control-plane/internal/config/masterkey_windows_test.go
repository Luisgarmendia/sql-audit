//go:build windows

package config

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestDPAPIRoundTripAndEntropyBinding(t *testing.T) {
	p := platformProtector()
	plain := bytes.Repeat([]byte{4}, 32)
	blob, err := p.Protect(plain, []byte("a"))
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(blob, plain) {
		t.Fatal("blob holds the plain key")
	}
	got, err := p.Unprotect(blob, []byte("a"))
	if err != nil || !bytes.Equal(got, plain) {
		t.Fatalf("round trip: %v", err)
	}
	if _, err := p.Unprotect(blob, []byte("b")); err == nil {
		t.Fatal("different entropy accepted")
	}
}

func TestRealMasterKeyOnWindowsIsDPAPIOnly(t *testing.T) {
	dir := t.TempDir()
	k, err := MasterKey(dir, envOf(nil), quiet)
	if err != nil {
		t.Fatal(err)
	}
	if exists(t, filepath.Join(dir, "master.key")) || !exists(t, filepath.Join(dir, "master.key.dpapi")) {
		t.Fatal("expected only master.key.dpapi")
	}
	k2, err := MasterKey(dir, envOf(nil), quiet)
	if err != nil || !bytes.Equal(k, k2) {
		t.Fatalf("reload: %v", err)
	}
	// A copy placed in another directory cannot be unprotected (entropy).
	other := t.TempDir()
	blob, _ := os.ReadFile(filepath.Join(dir, "master.key.dpapi"))
	if err := os.WriteFile(filepath.Join(other, "master.key.dpapi"), blob, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := MasterKey(other, envOf(nil), quiet); !errors.Is(err, ErrMasterKeyBound) {
		t.Fatalf("want ErrMasterKeyBound, got %v", err)
	}
}
