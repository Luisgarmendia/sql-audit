package main

import (
	"encoding/json"
	"io"
	"os"
	"path/filepath"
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
	if got != want {
		t.Errorf("latest.json = %+v, want %+v", got, want)
	}
}
