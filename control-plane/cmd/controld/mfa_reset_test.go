package main

import (
	"bytes"
	"context"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func seedMFAEnrollment(t *testing.T, dbPath, username string) {
	t.Helper()
	st, err := store.Open(dbPath)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = st.Close() }()
	key := bytes.Repeat([]byte{9}, 32)
	if err := st.CreateMFAEnrollment(context.Background(), key, username, "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
		[]string{strings.Repeat("a", 64)}, time.Date(2026, 5, 1, 9, 0, 0, 0, time.UTC)); err != nil {
		t.Fatal(err)
	}
}

func hasMFAEnrollment(t *testing.T, dbPath, username string) bool {
	t.Helper()
	st, err := store.Open(dbPath)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = st.Close() }()
	_, ok, err := st.GetMFAEnrollment(context.Background(), bytes.Repeat([]byte{9}, 32), username)
	if err != nil {
		t.Fatal(err)
	}
	return ok
}

func TestMFAResetCommandDeletesNormalizedUsername(t *testing.T) {
	dir := t.TempDir()
	dbPath := filepath.Join(dir, "controld.db")
	seedMFAEnrollment(t, dbPath, "alice")
	seedMFAEnrollment(t, dbPath, "bob")
	var out bytes.Buffer
	getenv := func(string) string { return "" }
	if err := mfaResetCommand([]string{"--username", " Alice ", "--data-dir", dir}, &out, getenv); err != nil {
		t.Fatalf("mfa-reset: %v", err)
	}
	if got := strings.TrimSpace(out.String()); got != "MFA reset for alice" {
		t.Fatalf("output = %q, want MFA reset for alice", got)
	}
	if hasMFAEnrollment(t, dbPath, "alice") {
		t.Fatal("alice enrollment still present after reset")
	}
	if !hasMFAEnrollment(t, dbPath, "bob") {
		t.Fatal("reset deleted unrelated bob enrollment")
	}
}

func TestMFAResetCommandMissingUsernameAndUnknownEnrollment(t *testing.T) {
	dir := t.TempDir()
	dbPath := filepath.Join(dir, "controld.db")
	seedMFAEnrollment(t, dbPath, "alice")
	var out bytes.Buffer
	getenv := func(string) string { return "" }
	if err := mfaResetCommand([]string{"--data-dir", dir, "--username", "  "}, &out, getenv); err == nil {
		t.Fatal("mfa-reset without username succeeded")
	}
	st, err := store.OpenExisting(dbPath)
	if err != nil {
		t.Fatalf("missing username removed or broke the database: %v", err)
	}
	if err := st.Close(); err != nil {
		t.Fatal(err)
	}
	out.Reset()
	if err := mfaResetCommand([]string{"--data-dir", dir, "--username", "ghost"}, &out, getenv); err != nil {
		t.Fatalf("unknown enrollment must succeed idempotently: %v", err)
	}
	if !strings.Contains(out.String(), "MFA reset for ghost") || !strings.Contains(out.String(), "no enrollment found") {
		t.Fatalf("unknown enrollment output = %q", out.String())
	}
	out.Reset()
	if err := mfaResetCommand([]string{"--data-dir", dir, "--username", "ghost"}, &out, getenv); err != nil {
		t.Fatalf("second unknown reset: %v", err)
	}
}

func TestMFAResetCommandUsesDBPathAndEnvDefaults(t *testing.T) {
	t.Run("explicit db-path overrides data-dir", func(t *testing.T) {
		dir := t.TempDir()
		dbPath := filepath.Join(dir, "custom.db")
		seedMFAEnrollment(t, dbPath, "carol")
		var out bytes.Buffer
		getenv := func(string) string { return "" }
		if err := mfaResetCommand([]string{"-username", "CAROL", "--data-dir", t.TempDir(), "--db-path", dbPath}, &out, getenv); err != nil {
			t.Fatal(err)
		}
		if strings.TrimSpace(out.String()) != "MFA reset for carol" {
			t.Fatalf("output = %q", out.String())
		}
		if hasMFAEnrollment(t, dbPath, "carol") {
			t.Fatal("carol enrollment still present")
		}
	})
	t.Run("env data dir and missing database", func(t *testing.T) {
		dir := t.TempDir()
		dbPath := filepath.Join(dir, "controld.db")
		seedMFAEnrollment(t, dbPath, "dave")
		var out bytes.Buffer
		getenv := func(k string) string {
			if k == "CONTROLD_DATA_DIR" {
				return dir
			}
			return ""
		}
		if err := mfaResetCommand([]string{"--username", "dave"}, &out, getenv); err != nil {
			t.Fatal(err)
		}
		if hasMFAEnrollment(t, dbPath, "dave") {
			t.Fatal("dave enrollment still present")
		}
		if err := mfaResetCommand([]string{"--username", "dave", "--data-dir", t.TempDir()}, &out, getenv); err == nil {
			t.Fatal("mfa-reset created or accepted a missing database")
		}
	})
}
