//go:build !windows

package svc

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
)

func TestCheckHTTPTLSReadable(t *testing.T) {
	dir := t.TempDir()
	cert := filepath.Join(dir, "c.pem")
	key := filepath.Join(dir, "k.pem")
	for _, f := range []string{cert, key} {
		if err := os.WriteFile(f, []byte("x"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	st, err := os.Stat(key)
	if err != nil {
		t.Fatal(err)
	}
	owner := int(st.Sys().(*syscall.Stat_t).Uid)
	// A service account that is neither the owner nor the group of the files.
	svcUID, svcGID := owner+1, int(st.Sys().(*syscall.Stat_t).Gid)+1
	opts := InstallOptions{HTTPTLSCert: cert, HTTPTLSKey: key}

	unitBefore, unitErr := os.Stat(UnitPath)

	t.Run("unreadable names the chgrp fix", func(t *testing.T) {
		err := checkHTTPTLSReadable(opts, svcUID, svcGID)
		if err == nil || !strings.Contains(err.Error(), "chgrp sqlaudit "+cert) || !strings.Contains(err.Error(), "chmod 0640") {
			t.Fatalf("err = %v", err)
		}
	})
	t.Run("readable passes", func(t *testing.T) {
		for _, f := range []string{cert, key} {
			if err := os.Chmod(f, 0o644); err != nil {
				t.Fatal(err)
			}
		}
		if err := checkHTTPTLSReadable(opts, svcUID, svcGID); err != nil {
			t.Fatal(err)
		}
	})
	t.Run("missing file is an error", func(t *testing.T) {
		err := checkHTTPTLSReadable(InstallOptions{HTTPTLSCert: filepath.Join(dir, "none"), HTTPTLSKey: key}, svcUID, svcGID)
		if !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("err = %v", err)
		}
	})
	t.Run("self-signed needs no operator files", func(t *testing.T) {
		if err := checkHTTPTLSReadable(InstallOptions{HTTPTLSSelfSigned: true, HTTPTLSCert: "/nope", HTTPTLSKey: "/nope"}, svcUID, svcGID); err != nil {
			t.Fatal(err)
		}
	})

	unitAfter, unitAfterErr := os.Stat(UnitPath)
	if (unitErr == nil) != (unitAfterErr == nil) || (unitErr == nil && !unitBefore.ModTime().Equal(unitAfter.ModTime())) {
		t.Fatal("the readability check touched the unit file")
	}
}
