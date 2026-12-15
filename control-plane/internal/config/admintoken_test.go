package config

import (
	"bytes"
	"encoding/base64"
	"log/slog"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestAdminTokenGeneratesOnceAndReuses(t *testing.T) {
	path := filepath.Join(t.TempDir(), "sub", "admin.token")
	var logs bytes.Buffer
	log := slog.New(slog.NewTextHandler(&logs, nil))

	tok, err := AdminToken(path, envOf(nil), log)
	if err != nil {
		t.Fatalf("generate: %v", err)
	}
	raw, err := base64.RawURLEncoding.DecodeString(tok)
	if err != nil || len(raw) != 32 || len(tok) != 43 {
		t.Fatalf("token %q: len %d, decode err %v", tok, len(tok), err)
	}
	data, err := os.ReadFile(path)
	if err != nil || strings.TrimSpace(string(data)) != tok {
		t.Fatalf("file content mismatch: %q err %v", data, err)
	}
	if runtime.GOOS != "windows" {
		if fi, _ := os.Stat(path); fi.Mode().Perm() != 0o600 {
			t.Fatalf("mode = %v, want 0600", fi.Mode().Perm())
		}
	}
	if !strings.Contains(logs.String(), "admin token written to") || !strings.Contains(logs.String(), "admin.token") {
		t.Fatalf("missing written log: %s", logs.String())
	}
	if strings.Contains(logs.String(), tok) {
		t.Fatal("token leaked into logs")
	}

	logs.Reset()
	again, err := AdminToken(path, envOf(nil), log)
	if err != nil || again != tok {
		t.Fatalf("reuse = %q err %v, want %q", again, err, tok)
	}
	if strings.Contains(logs.String(), "written") || strings.Contains(logs.String(), tok) {
		t.Fatalf("reuse logged unexpectedly: %s", logs.String())
	}
}

func TestAdminTokenEnv(t *testing.T) {
	path := filepath.Join(t.TempDir(), "admin.token")
	log := slog.New(slog.NewTextHandler(&bytes.Buffer{}, nil))
	long := strings.Repeat("a", 32)

	tok, err := AdminToken(path, envOf(map[string]string{"CONTROLD_ADMIN_TOKEN": long}), log)
	if err != nil || tok != long {
		t.Fatalf("env token = %q err %v", tok, err)
	}
	if _, err := os.Stat(path); err == nil {
		t.Fatal("env token must not create the file")
	}

	var logs bytes.Buffer
	short := strings.Repeat("b", 31)
	_, err = AdminToken(path, envOf(map[string]string{"CONTROLD_ADMIN_TOKEN": short}), slog.New(slog.NewTextHandler(&logs, nil)))
	if err == nil {
		t.Fatal("short env token accepted")
	}
	if strings.Contains(err.Error(), short) || strings.Contains(logs.String(), short) {
		t.Fatal("short token leaked")
	}
	if _, err := os.Stat(path); err == nil {
		t.Fatal("rejected env token must not create the file")
	}
}

func TestAdminTokenRejectsShortFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), "admin.token")
	if err := os.WriteFile(path, []byte("short\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := AdminToken(path, envOf(nil), slog.New(slog.NewTextHandler(&bytes.Buffer{}, nil))); err == nil {
		t.Fatal("short file token accepted")
	}
}

func TestLoadAdminTokenFile(t *testing.T) {
	c, err := Load([]string{"--data-dir", "d"}, envOf(nil))
	if err != nil || c.AdminTokenFile != filepath.Join("d", "admin.token") {
		t.Fatalf("default = %q err %v", c.AdminTokenFile, err)
	}
	c, _ = Load([]string{"--admin-token-file", "f.tok"}, envOf(map[string]string{"CONTROLD_ADMIN_TOKEN_FILE": "e.tok"}))
	if c.AdminTokenFile != "f.tok" {
		t.Fatalf("flag = %q", c.AdminTokenFile)
	}
	c, _ = Load(nil, envOf(map[string]string{"CONTROLD_ADMIN_TOKEN_FILE": "e.tok"}))
	if c.AdminTokenFile != "e.tok" {
		t.Fatalf("env = %q", c.AdminTokenFile)
	}
}
