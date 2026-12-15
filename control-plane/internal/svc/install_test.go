package svc

import (
	"context"
	"errors"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestInstallServiceNonElevatedFailsAndChangesNothing(t *testing.T) {
	base := t.TempDir()
	opts := InstallOptions{
		InstallDir:     filepath.Join(base, "install"),
		DataDir:        filepath.Join(base, "data"),
		HTTPAddr:       "127.0.0.1:8080",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: filepath.Join(base, "data", "agent-bin"),
		AdvertiseAddr:  "https://testhost:9443",
	}
	adminErr := errors.New("this command requires administrator privileges: run elevated")
	applied := false
	err := installServiceWith(context.Background(), opts, slog.Default(),
		func() error { return adminErr },
		func(context.Context, InstallOptions, *slog.Logger) error {
			applied = true
			return nil
		})
	if !errors.Is(err, adminErr) {
		t.Fatalf("err = %v, want admin error", err)
	}
	if !strings.Contains(strings.ToLower(err.Error()), "administrator privileges") {
		t.Fatalf("error is not the admin error: %v", err)
	}
	if applied {
		t.Fatal("platform install ran without privileges")
	}
	for _, dir := range []string{opts.InstallDir, opts.DataDir} {
		if _, statErr := os.Stat(dir); !errors.Is(statErr, os.ErrNotExist) {
			t.Fatalf("%s changed by rejected install: %v", dir, statErr)
		}
	}
}

func TestUninstallServiceNonElevatedFailsAndChangesNothing(t *testing.T) {
	dataDir := filepath.Join(t.TempDir(), "data")
	adminErr := errors.New("this command requires administrator privileges: run elevated")
	removed := false
	err := uninstallServiceWith(context.Background(), UninstallOptions{DataDir: dataDir}, slog.Default(),
		func() error { return adminErr },
		func(context.Context, UninstallOptions, *slog.Logger) error {
			removed = true
			return nil
		})
	if !errors.Is(err, adminErr) {
		t.Fatalf("err = %v, want admin error", err)
	}
	if removed {
		t.Fatal("platform uninstall ran without privileges")
	}
}

func TestInstallOptionsKeepExplicitDBPath(t *testing.T) {
	// Service mode stores its database in the data dir by default; the
	// foreground default stays controld.db (covered in config tests).
	opts := InstallOptions{
		InstallDir:     `C:\Program Files\SQL Audit Platform\platform`,
		DataDir:        `C:\ProgramData\SQL Audit Platform\platform`,
		HTTPAddr:       "127.0.0.1:8080",
		GRPCAddr:       "0.0.0.0:9443",
		AgentBinaryDir: `C:\ProgramData\SQL Audit Platform\platform\agent-bin`,
		AdvertiseAddr:  "https://testhost:9443",
	}
	if err := validateInstallOptions(opts); err != nil {
		t.Fatalf("valid options rejected: %v", err)
	}
	bad := opts
	bad.HTTPAddr = "0.0.0.0:8080"
	if err := validateInstallOptions(bad); err == nil {
		t.Fatal("non-loopback http addr accepted")
	}
}
