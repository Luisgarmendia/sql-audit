package main

import (
	"bytes"
	"crypto/ed25519"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/update"
)

const testChangelog = "# T\n\n## [1.2.3] - 2026-05-02\n\n### Mejoras\n\n- **Nuevo** `x`.\n\n## [1.2.2] - 2026-05-01\n\n### Correcciones\n\n- Arreglo.\n"

// shippedDescriptor is latest.json exactly as controld v0.1.38 to v0.1.42
// declare it (internal/update/check.go and assets.go at those tags).
type shippedDescriptor struct {
	Version   string `json:"version"`
	Installer string `json:"installer"`
	SHA256    string `json:"sha256"`
	Manifest  string `json:"manifest"`
	Assets    []struct {
		OS     string `json:"os"`
		Arch   string `json:"arch"`
		Kind   string `json:"kind"`
		Name   string `json:"name"`
		SHA256 string `json:"sha256"`
	} `json:"assets,omitempty"`
}

func TestAddNotesThenSignIsAcceptedByShippedClients(t *testing.T) {
	dir := t.TempDir()
	cl, latest := filepath.Join(dir, "CHANGELOG.md"), filepath.Join(dir, "latest.json")
	writeFile(t, cl, []byte(testChangelog))
	original := `{"version":"1.2.3","installer":"setup.exe","sha256":"aa","manifest":"m.json","assets":[{"os":"linux","arch":"amd64","kind":"agent","name":"a.tar.gz","sha256":"bb"}]}`
	writeFile(t, latest, []byte(original))
	// Adding twice (a re-run) gives the same bytes.
	var first []byte
	for i := range 2 {
		if err := run([]string{"-changelog", cl, "-latest", latest}, io.Discard, io.Discard); err != nil {
			t.Fatalf("add notes: %v", err)
		}
		got, _ := os.ReadFile(latest)
		if i == 0 {
			first = got
		} else if !bytes.Equal(first, got) {
			t.Fatalf("not idempotent: %s", got)
		}
	}
	key, pub := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)
	if err := run([]string{"-latest", latest}, io.Discard, io.Discard); err != nil {
		t.Fatalf("sign: %v", err)
	}
	payload, _ := os.ReadFile(latest)
	sig, _ := os.ReadFile(latest + ".sig")

	// Shipped rules: 1 MiB limit, signature over the exact bytes, then
	// json.Unmarshal that ignores unknown fields.
	if len(payload) > 1<<20 {
		t.Fatalf("latest.json is %d bytes", len(payload))
	}
	env, err := update.ParseEnvelope(sig)
	if err != nil {
		t.Fatal(err)
	}
	verify := func(p []byte) error { return update.Verify(ed25519.PublicKey(pub), update.ReleaseKeyID, p, env) }
	if err := verify(payload); err != nil {
		t.Fatal(err)
	}
	if verify(bytes.Replace(payload, []byte("Arreglo"), []byte("Otro"), 1)) == nil {
		t.Fatal("the signature does not cover the notes")
	}
	var old, before shippedDescriptor
	if err := json.Unmarshal(payload, &old); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(original), &before); err != nil {
		t.Fatal(err)
	}
	gotOld, _ := json.Marshal(old)
	wantOld, _ := json.Marshal(before)
	if !bytes.Equal(gotOld, wantOld) {
		t.Fatalf("shipped view changed: %s", gotOld)
	}
	var now struct {
		Notes []update.Release `json:"notes"`
	}
	if err := json.Unmarshal(payload, &now); err != nil || len(now.Notes) != 2 || now.Notes[0].Version != "1.2.3" || now.Notes[0].Groups[0].Items[0] != "**Nuevo** `x`." {
		t.Fatalf("notes = %+v, %v", now.Notes, err)
	}
}

func TestChangelogValidationAndBody(t *testing.T) {
	dir := t.TempDir()
	cl, body, latest := filepath.Join(dir, "CHANGELOG.md"), filepath.Join(dir, "body.md"), filepath.Join(dir, "latest.json")
	writeFile(t, cl, []byte(testChangelog))
	var out bytes.Buffer
	if err := run([]string{"-changelog", cl}, &out, io.Discard); err != nil || out.String() != "changelog ok: 2 versions\n" {
		t.Fatalf("validate: %q, %v", out.String(), err)
	}
	if err := run([]string{"-changelog", cl, "-version", "1.2.3", "-previous", "v1.2.2", "-body", body}, io.Discard, io.Discard); err != nil {
		t.Fatal(err)
	}
	got, _ := os.ReadFile(body)
	want := "### Mejoras\n\n- **Nuevo** `x`.\n\n**Cambios completos**: https://github.com/Luisgarmendia/sql-audit/compare/v1.2.2...v1.2.3\n"
	if string(got) != want {
		t.Fatalf("body = %q", got)
	}

	missing := `{"version":"9.0.0"}`
	writeFile(t, latest, []byte(missing))
	for name, args := range map[string][]string{
		"missing section":      {"-changelog", cl, "-version", "9.0.0"},
		"body needs version":   {"-changelog", cl, "-body", body},
		"notes without entry":  {"-changelog", cl, "-latest", latest},
		"verify with changes":  {"-changelog", cl, "-latest", latest, "-verify"},
		"unreadable changelog": {"-changelog", filepath.Join(dir, "none.md")},
	} {
		if err := run(args, io.Discard, io.Discard); err == nil {
			t.Errorf("%s: no error", name)
		}
	}
	if got, _ := os.ReadFile(latest); string(got) != missing {
		t.Errorf("latest.json changed: %s", got)
	}
	writeFile(t, cl, []byte(strings.Replace(testChangelog, "### Mejoras", "### Otros", 1)))
	if err := run([]string{"-changelog", cl}, io.Discard, io.Discard); err == nil || !strings.Contains(err.Error(), "unknown group") {
		t.Errorf("broken changelog: %v", err)
	}
}
