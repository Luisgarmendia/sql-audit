package main

import (
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"reflect"
	"testing"

	"github.com/sqlaudit/control-plane/internal/packhost"
)

func TestRunWritesLatestDescriptor(t *testing.T) {
	dir := t.TempDir()
	write := func(name, content string) string {
		t.Helper()
		p := filepath.Join(dir, name)
		if err := os.WriteFile(p, []byte(content), 0o644); err != nil {
			t.Fatalf("write %s: %v", p, err)
		}
		return p
	}

	out := filepath.Join(dir, "dist", "sqlaudit-platform-setup-0.1.18.exe")
	latestPath := filepath.Join(dir, "dist", "latest.json")
	err := run([]string{
		"-setup", write("setup.exe", "MZ-stub"),
		"-out", out,
		"-version", "0.1.18",
		"-controld", write("controld.exe", "controld"),
		"-desktop", write("desktop.exe", "desktop"),
		"-tui", write("sqlaudit-tui.exe", "tui"),
		"-agent", write("agent.exe", "agent"),
		"-agent-setup", write("agent-setup.exe", "agent-setup"),
		"-latest", latestPath,
	}, io.Discard, io.Discard)
	if err != nil {
		t.Fatalf("run: %v", err)
	}

	installer, err := os.ReadFile(out)
	if err != nil {
		t.Fatalf("read installer: %v", err)
	}
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		t.Fatalf("read latest.json: %v", err)
	}
	var got packhost.Latest
	if err := json.Unmarshal(raw, &got); err != nil {
		t.Fatalf("decode latest.json: %v", err)
	}
	want := packhost.NewLatest("0.1.18", installer,
		"sqlaudit-platform-setup-0.1.18.exe",
		"sqlaudit-platform-setup-0.1.18.manifest.json")
	if !reflect.DeepEqual(got, want) {
		t.Errorf("latest.json = %+v, want %+v", got, want)
	}

	manifestRaw, err := os.ReadFile(filepath.Join(dir, "dist", "sqlaudit-platform-setup-0.1.18.manifest.json"))
	if err != nil {
		t.Fatalf("read manifest: %v", err)
	}
	var manifest packhost.Manifest
	if err := json.Unmarshal(manifestRaw, &manifest); err != nil {
		t.Fatalf("decode manifest: %v", err)
	}
	wantFiles := []packhost.ManifestFile{
		{Name: "controld.exe", SHA256: packhost.SHA256Hex([]byte("controld"))},
		{Name: "sql-audit-desktop.exe", SHA256: packhost.SHA256Hex([]byte("desktop"))},
		{Name: "sqlaudit-tui.exe", SHA256: packhost.SHA256Hex([]byte("tui"))},
		{Name: "agent-bin/agent-bin.exe", SHA256: packhost.SHA256Hex([]byte("agent"))},
		{Name: "agent-bin/sqlaudit-agent-setup.exe", SHA256: packhost.SHA256Hex([]byte("agent-setup"))},
	}
	if !reflect.DeepEqual(manifest.Files, wantFiles) {
		t.Errorf("manifest files = %+v, want %+v", manifest.Files, wantFiles)
	}
}

func TestRunAppendAssetsUpdatesLatestInPlace(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	base, err := packhost.NewLatest("0.2.0", []byte("installer"), "setup.exe", "m.json").JSON()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(latestPath, base, 0o644); err != nil {
		t.Fatal(err)
	}
	tarball := filepath.Join(dir, "sqlaudit-controld-0.2.0-linux-amd64.tar.gz")
	if err := os.WriteFile(tarball, []byte("tar bytes"), 0o644); err != nil {
		t.Fatal(err)
	}
	err = run([]string{"-append-assets", "-latest", latestPath, "-asset", "linux/amd64/controld=" + tarball}, io.Discard, io.Discard)
	if err != nil {
		t.Fatalf("run: %v", err)
	}
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		t.Fatal(err)
	}
	var got packhost.Latest
	if err := json.Unmarshal(raw, &got); err != nil {
		t.Fatal(err)
	}
	want := packhost.NewAsset("linux", "amd64", packhost.KindControld, filepath.Base(tarball), []byte("tar bytes"))
	if got.Version != "0.2.0" || len(got.Assets) != 2 || got.Assets[1] != want {
		t.Fatalf("latest.json = %s", raw)
	}

	// A bad spec or a missing file fails and leaves the descriptor untouched.
	for _, spec := range []string{"linux/amd64/controld", "linux/amd64/bogus=" + tarball, "linux/amd64/agent=" + filepath.Join(dir, "missing.tar.gz")} {
		if err := run([]string{"-append-assets", "-latest", latestPath, "-asset", spec}, io.Discard, io.Discard); err == nil {
			t.Errorf("spec %q was accepted", spec)
		}
	}
	after, _ := os.ReadFile(latestPath)
	if string(after) != string(raw) {
		t.Errorf("latest.json changed after failed runs: %s", after)
	}
}
