package packhost

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func sampleFiles() []File {
	return []File{
		{Name: EntryNames[0], Data: []byte("controld-binary")},
		{Name: EntryNames[1], Data: []byte("desktop-binary")},
		{Name: EntryNames[2], Data: []byte("tui-binary")},
		{Name: EntryNames[3], Data: []byte("agent-binary")},
		{Name: EntryNames[4], Data: []byte("agent-setup-binary")},
	}
}

func TestEntryNamesFixedPayloadOrder(t *testing.T) {
	want := []string{
		"controld.exe",
		"sql-audit-desktop.exe",
		"sqlaudit-tui.exe",
		"agent-bin/agent-bin.exe",
		"agent-bin/sqlaudit-agent-setup.exe",
	}
	if !slices.Equal(EntryNames, want) {
		t.Fatalf("EntryNames = %v, want %v", EntryNames, want)
	}
}

func writeFile(t *testing.T, dir, name, content string) string {
	t.Helper()
	p := filepath.Join(dir, name)
	if err := os.WriteFile(p, []byte(content), 0o644); err != nil {
		t.Fatalf("write %s: %v", p, err)
	}
	return p
}

func TestTrailerBytes(t *testing.T) {
	tr := Trailer(0x0102030405060708)
	want := []byte{
		0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01,
		'S', 'Q', 'L', 'A', 'U', 'P', 'T', '1',
	}
	if !bytes.Equal(tr[:], want) {
		t.Fatalf("trailer = %x, want %x", tr, want)
	}
	if len(tr) != TrailerLen {
		t.Fatalf("trailer length = %d, want %d", len(tr), TrailerLen)
	}
}

func TestBuildZipEntryNamesOrderAndDeterminism(t *testing.T) {
	files := sampleFiles()
	first, err := BuildZip(files)
	if err != nil {
		t.Fatalf("BuildZip: %v", err)
	}
	second, err := BuildZip(files)
	if err != nil {
		t.Fatalf("BuildZip second: %v", err)
	}
	if !bytes.Equal(first, second) {
		t.Fatal("BuildZip is not deterministic")
	}

	zr, err := zip.NewReader(bytes.NewReader(first), int64(len(first)))
	if err != nil {
		t.Fatalf("open zip: %v", err)
	}
	if len(zr.File) != len(EntryNames) {
		t.Fatalf("zip has %d entries, want %d", len(zr.File), len(EntryNames))
	}
	for i, wantName := range EntryNames {
		f := zr.File[i]
		if f.Name != wantName {
			t.Errorf("entry %d name = %q, want %q", i, f.Name, wantName)
		}
		if f.Method != zip.Deflate {
			t.Errorf("entry %q method = %d, want deflate", f.Name, f.Method)
		}
		if !f.Modified.Equal(fixedModTime) {
			t.Errorf("entry %q time = %v, want %v", f.Name, f.Modified, fixedModTime)
		}
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open entry %q: %v", f.Name, err)
		}
		var buf bytes.Buffer
		if _, err := buf.ReadFrom(rc); err != nil {
			t.Fatalf("read entry %q: %v", f.Name, err)
		}
		_ = rc.Close()
		if !bytes.Equal(buf.Bytes(), files[i].Data) {
			t.Errorf("entry %q data mismatch", f.Name)
		}
	}
}

func TestBuildZipRejectsBadEntries(t *testing.T) {
	valid := sampleFiles()

	missing := valid[:4]
	if _, err := BuildZip(missing); err == nil {
		t.Error("BuildZip accepted a missing entry")
	}

	emptyData := sampleFiles()
	emptyData[1].Data = nil
	if _, err := BuildZip(emptyData); err == nil {
		t.Error("BuildZip accepted an empty entry")
	}

	reordered := sampleFiles()
	reordered[0], reordered[1] = reordered[1], reordered[0]
	if _, err := BuildZip(reordered); err == nil {
		t.Error("BuildZip accepted reordered entries")
	}

	renamed := sampleFiles()
	renamed[3].Name = "agent-bin.exe"
	if _, err := BuildZip(renamed); err == nil {
		t.Error("BuildZip accepted a renamed entry")
	}
}

func TestCollectRejectsMissingInputs(t *testing.T) {
	dir := t.TempDir()
	src := Sources{
		ControlD:   writeFile(t, dir, "controld.exe", "c"),
		Desktop:    writeFile(t, dir, "desktop.exe", "d"),
		TUI:        filepath.Join(dir, "does-not-exist-tui.exe"),
		Agent:      writeFile(t, dir, "agent.exe", "a"),
		AgentSetup: writeFile(t, dir, "agent-setup.exe", "s"),
	}
	if _, err := Collect(src); err == nil {
		t.Fatal("Collect accepted a missing input")
	}

	src.TUI = writeFile(t, dir, "sqlaudit-tui.exe", "t")
	files, err := Collect(src)
	if err != nil {
		t.Fatalf("Collect valid inputs: %v", err)
	}
	for i, name := range EntryNames {
		if files[i].Name != name {
			t.Errorf("collected entry %d name = %q, want %q", i, files[i].Name, name)
		}
	}

	// A directory is not a usable input.
	src.TUI = dir
	if _, err := Collect(src); err == nil {
		t.Error("Collect accepted a directory as an input")
	}

	// Empty files are rejected.
	src.TUI = writeFile(t, dir, "empty.exe", "")
	if _, err := Collect(src); err == nil {
		t.Error("Collect accepted an empty input")
	}
}

func TestAssembleWritesTrailerAndRejectsExistingPayload(t *testing.T) {
	zipBytes := []byte("zip-payload")
	stub := []byte("MZ-stub")

	out, err := Assemble(stub, zipBytes)
	if err != nil {
		t.Fatalf("Assemble: %v", err)
	}
	if !bytes.HasPrefix(out, stub) {
		t.Fatal("installer does not start with the stub")
	}
	if len(out) != len(stub)+len(zipBytes)+TrailerLen {
		t.Fatalf("installer length = %d, want %d", len(out), len(stub)+len(zipBytes)+TrailerLen)
	}
	wantTrailer := Trailer(uint64(len(zipBytes)))
	if !bytes.HasSuffix(out, wantTrailer[:]) {
		t.Fatalf("installer trailer = %x, want %x", out[len(out)-TrailerLen:], wantTrailer)
	}
	if !HasPayload(out) {
		t.Fatal("HasPayload(installer) = false")
	}
	if HasPayload(stub) {
		t.Fatal("HasPayload(plain stub) = true")
	}

	if _, err := Assemble(out, zipBytes); err == nil {
		t.Fatal("Assemble accepted a stub that already has a payload")
	}
	if _, err := Assemble(nil, zipBytes); err == nil {
		t.Fatal("Assemble accepted an empty stub")
	}
	if _, err := Assemble(stub, nil); err == nil {
		t.Fatal("Assemble accepted an empty payload")
	}
}

func TestLatestDescriptorExactJSON(t *testing.T) {
	installer := []byte("installer-bytes")
	sum := sha256.Sum256(installer)
	l := NewLatest(
		"0.1.18",
		installer,
		"sqlaudit-platform-setup-0.1.18.exe",
		"sqlaudit-platform-setup-0.1.18.manifest.json",
	)
	raw, err := l.JSON()
	if err != nil {
		t.Fatalf("latest JSON: %v", err)
	}
	want := `{"version":"0.1.18","installer":"sqlaudit-platform-setup-0.1.18.exe","sha256":"` +
		hex.EncodeToString(sum[:]) +
		`","manifest":"sqlaudit-platform-setup-0.1.18.manifest.json",` +
		`"assets":[{"os":"windows","arch":"amd64","kind":"platform-installer","name":"sqlaudit-platform-setup-0.1.18.exe","sha256":"` +
		hex.EncodeToString(sum[:]) + `"}]}`
	if string(raw) != want {
		t.Errorf("latest JSON = %s, want %s", raw, want)
	}
}

func TestLatestKeepsLegacyFieldsForOldClients(t *testing.T) {
	raw, err := NewLatest("0.1.18", []byte("installer-bytes"), "setup.exe", "m.json").JSON()
	if err != nil {
		t.Fatal(err)
	}
	// An old client decodes only these four fields and must still read them.
	var old struct {
		Version, Installer, SHA256, Manifest string
	}
	if err := json.Unmarshal(raw, &old); err != nil {
		t.Fatal(err)
	}
	if old.Version != "0.1.18" || old.Installer != "setup.exe" || old.Manifest != "m.json" || old.SHA256 != SHA256Hex([]byte("installer-bytes")) {
		t.Errorf("legacy fields = %+v", old)
	}
}

func TestAppendAssetsAddsLinuxAssetsAndKeepsEverythingElse(t *testing.T) {
	base, err := NewLatest("0.2.0", []byte("installer"), "setup.exe", "m.json").JSON()
	if err != nil {
		t.Fatal(err)
	}
	agent := NewAsset("linux", "amd64", KindAgent, "sqlaudit-agent-0.2.0-linux-amd64.tar.gz", []byte("agent tar"))
	controld := NewAsset("linux", "amd64", KindControld, "sqlaudit-controld-0.2.0-linux-amd64.tar.gz", []byte("controld tar"))
	out, err := AppendAssets(base, []Asset{agent, controld})
	if err != nil {
		t.Fatalf("AppendAssets: %v", err)
	}
	var got Latest
	if err := json.Unmarshal(out, &got); err != nil {
		t.Fatal(err)
	}
	if got.Version != "0.2.0" || got.Installer != "setup.exe" || got.Manifest != "m.json" || got.SHA256 != SHA256Hex([]byte("installer")) {
		t.Errorf("legacy fields changed: %+v", got)
	}
	if len(got.Assets) != 3 || got.Assets[0].Kind != KindPlatformInstaller || got.Assets[1] != agent || got.Assets[2] != controld {
		t.Errorf("assets = %+v", got.Assets)
	}
	if agent.SHA256 != SHA256Hex([]byte("agent tar")) {
		t.Errorf("asset sha256 = %s", agent.SHA256)
	}
}

func TestAppendAssetsRejectsBadInput(t *testing.T) {
	base, err := NewLatest("0.2.0", []byte("installer"), "setup.exe", "m.json").JSON()
	if err != nil {
		t.Fatal(err)
	}
	good := NewAsset("linux", "amd64", KindAgent, "sqlaudit-agent-0.2.0-linux-amd64.tar.gz", []byte("x"))
	for name, assets := range map[string][]Asset{
		"unknown kind":                   {NewAsset("linux", "amd64", "bogus", "a.tar.gz", []byte("x"))},
		"path in name":                   {NewAsset("linux", "amd64", KindAgent, "../a.tar.gz", []byte("x"))},
		"empty os":                       {NewAsset("", "amd64", KindAgent, "a.tar.gz", []byte("x"))},
		"duplicate slot":                 {good, good},
		"slot already in the descriptor": {NewAsset("windows", "amd64", KindPlatformInstaller, "other.exe", []byte("x"))},
	} {
		t.Run(name, func(t *testing.T) {
			if out, err := AppendAssets(base, assets); err == nil {
				t.Fatalf("AppendAssets = %s, want an error", out)
			}
		})
	}
	if _, err := AppendAssets([]byte("not json"), []Asset{good}); err == nil {
		t.Fatal("invalid descriptor was accepted")
	}
}

func TestManifestFieldsAndChecksumLine(t *testing.T) {
	files := sampleFiles()
	installer := []byte("installer-bytes")
	m := NewManifest("0.1.0", installer, files)

	if m.Name != ProductName || m.Version != "0.1.0" {
		t.Errorf("manifest name/version = %q/%q", m.Name, m.Version)
	}
	wantSum := sha256.Sum256(installer)
	if m.InstallerSHA256 != hex.EncodeToString(wantSum[:]) {
		t.Errorf("installer sha256 = %q, want %x", m.InstallerSHA256, wantSum)
	}
	if len(m.Files) != len(files) {
		t.Fatalf("manifest files = %d, want %d", len(m.Files), len(files))
	}
	for i, f := range files {
		want := sha256.Sum256(f.Data)
		if m.Files[i].Name != f.Name || m.Files[i].SHA256 != hex.EncodeToString(want[:]) {
			t.Errorf("manifest file %d = %+v, want name=%s sha256=%x", i, m.Files[i], f.Name, want)
		}
	}
	raw, err := m.JSON()
	if err != nil {
		t.Fatalf("manifest JSON: %v", err)
	}
	var decoded map[string]any
	if err := json.Unmarshal(raw, &decoded); err != nil {
		t.Fatalf("invalid manifest JSON: %v", err)
	}
	for _, key := range []string{"name", "version", "files", "installer_sha256"} {
		if _, ok := decoded[key]; !ok {
			t.Errorf("manifest JSON missing %q", key)
		}
	}

	line := ChecksumLine(m.InstallerSHA256, "sqlaudit-platform-setup-0.1.0.exe")
	wantLine := hex.EncodeToString(wantSum[:]) + "  sqlaudit-platform-setup-0.1.0.exe\n"
	if line != wantLine {
		t.Errorf("checksum line = %q, want %q", line, wantLine)
	}
}
