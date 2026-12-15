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

func envOf(m map[string]string) func(string) string { return func(k string) string { return m[k] } }

func TestMasterKeyFromEnv(t *testing.T) {
	raw := bytes.Repeat([]byte{7}, 32)
	dir := t.TempDir()
	got, err := MasterKey(dir, envOf(map[string]string{"CONTROLD_MASTER_KEY": base64.StdEncoding.EncodeToString(raw)}), slog.New(slog.DiscardHandler))
	if err != nil || !bytes.Equal(got, raw) {
		t.Fatalf("got %x, %v", got, err)
	}
	if entries, _ := os.ReadDir(dir); len(entries) != 0 {
		t.Fatal("env key must not create a key file")
	}
}

func TestMasterKeyInvalidEnv(t *testing.T) {
	for name, v := range map[string]string{
		"not base64": "!!!",
		"too short":  base64.StdEncoding.EncodeToString(make([]byte, 16)),
	} {
		t.Run(name, func(t *testing.T) {
			dir := t.TempDir()
			if _, err := MasterKey(dir, envOf(map[string]string{"CONTROLD_MASTER_KEY": v}), slog.New(slog.DiscardHandler)); err == nil {
				t.Fatal("expected error")
			}
			if entries, _ := os.ReadDir(dir); len(entries) != 0 {
				t.Fatal("invalid env must not create a key file")
			}
		})
	}
}

func TestMasterKeyGeneratedPersistedAndWarnsOnce(t *testing.T) {
	dir := t.TempDir()
	var buf bytes.Buffer
	log := slog.New(slog.NewTextHandler(&buf, nil))
	k1, err := MasterKey(dir, envOf(nil), log)
	if err != nil || len(k1) != 32 {
		t.Fatalf("len %d, %v", len(k1), err)
	}
	if !strings.Contains(buf.String(), "level=WARN") {
		t.Fatalf("no warning logged: %q", buf.String())
	}
	if strings.Contains(buf.String(), base64.StdEncoding.EncodeToString(k1)) {
		t.Fatal("key leaked into log")
	}
	if runtime.GOOS != "windows" {
		fi, err := os.Stat(filepath.Join(dir, "master.key"))
		if err != nil {
			t.Fatal(err)
		}
		if fi.Mode().Perm() != 0o600 {
			t.Fatalf("mode = %v", fi.Mode().Perm())
		}
	}
	buf.Reset()
	k2, err := MasterKey(dir, envOf(nil), log)
	if err != nil || !bytes.Equal(k1, k2) {
		t.Fatalf("second load differs: %v", err)
	}
	if strings.Contains(buf.String(), "level=WARN") {
		t.Fatalf("warning repeated: %q", buf.String())
	}
}

func TestMasterKeyCorruptFile(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "master.key"), []byte("garbage"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := MasterKey(dir, envOf(nil), slog.New(slog.DiscardHandler)); err == nil {
		t.Fatal("corrupt key file accepted")
	}
}

func TestLoadDataDir(t *testing.T) {
	c, err := Load(nil, envOf(map[string]string{"CONTROLD_DATA_DIR": "/d"}))
	if err != nil || c.DataDir != "/d" {
		t.Fatalf("%+v %v", c, err)
	}
	c, err = Load([]string{"--data-dir", "/f"}, envOf(map[string]string{"CONTROLD_DATA_DIR": "/d"}))
	if err != nil || c.DataDir != "/f" {
		t.Fatalf("%+v %v", c, err)
	}
	if _, err := Load([]string{"--data-dir", ""}, envOf(nil)); err == nil {
		t.Fatal("empty data dir accepted")
	}
}
