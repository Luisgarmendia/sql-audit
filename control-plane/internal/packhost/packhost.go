// Package packhost builds the host installer payload shared with the
// sqlaudit-platform-setup stub: `<stub bytes><zip><u64 LE length><"SQLAUPT1">`.
package packhost

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path"
	"strings"
	"time"
)

const (
	// Magic is the trailer suffix read by desktop/src/bin/platform_setup/payload.rs.
	Magic = "SQLAUPT1"
	// TrailerLen is the fixed trailer size: 8-byte length + 8-byte magic.
	TrailerLen = 16
	// ProductName identifies the installer in the manifest.
	ProductName = "sqlaudit-platform-setup"
	// DefaultVersion is used when the packager is invoked without -version.
	DefaultVersion = "0.1.0"
)

// EntryNames is the fixed payload zip order and naming expected by the setup stub.
var EntryNames = []string{
	"controld.exe",
	"sql-audit-desktop.exe",
	"sqlaudit-tui.exe",
	"agent-bin/agent-bin.exe",
	"agent-bin/sqlaudit-agent-setup.exe",
}

// fixedModTime keeps zip headers deterministic across builds.
var fixedModTime = time.Date(1980, 1, 1, 0, 0, 0, 0, time.UTC)

// File is one payload entry with its fixed zip name and content.
type File struct {
	Name string
	Data []byte
}

// Sources locates the built binaries that make up the host payload.
type Sources struct {
	ControlD   string
	Desktop    string
	TUI        string
	Agent      string
	AgentSetup string
}

// Trailer returns the 16-byte installer trailer: payload length as u64
// little-endian followed by the SQLAUPT1 magic.
func Trailer(payloadLen uint64) [TrailerLen]byte {
	var tr [TrailerLen]byte
	for i := 0; i < 8; i++ {
		tr[i] = byte(payloadLen >> (8 * i))
	}
	copy(tr[8:], Magic)
	return tr
}

// HasPayload reports whether b already ends with the host installer trailer.
func HasPayload(b []byte) bool {
	return len(b) >= TrailerLen && string(b[len(b)-len(Magic):]) == Magic
}

// Collect reads every payload input in EntryNames order. Missing, empty or
// non-file inputs are rejected with the entry name and path.
func Collect(s Sources) ([]File, error) {
	paths := []string{s.ControlD, s.Desktop, s.TUI, s.Agent, s.AgentSetup}
	files := make([]File, 0, len(EntryNames))
	for i, name := range EntryNames {
		path := paths[i]
		if path == "" {
			return nil, fmt.Errorf("payload input %s: no path provided", name)
		}
		info, err := os.Stat(path)
		if err != nil {
			return nil, fmt.Errorf("payload input %s (%s): %w", name, path, err)
		}
		if info.IsDir() {
			return nil, fmt.Errorf("payload input %s (%s): is a directory", name, path)
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return nil, fmt.Errorf("payload input %s (%s): %w", name, path, err)
		}
		if len(data) == 0 {
			return nil, fmt.Errorf("payload input %s (%s): is empty", name, path)
		}
		files = append(files, File{Name: name, Data: data})
	}
	return files, nil
}

// BuildZip creates the deterministic deflate zip payload. Entry count, names
// and order must match EntryNames, and every entry must have content.
func BuildZip(files []File) ([]byte, error) {
	if len(files) != len(EntryNames) {
		return nil, fmt.Errorf("zip payload: got %d entries, want %d", len(files), len(EntryNames))
	}
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for i, f := range files {
		if f.Name != EntryNames[i] {
			return nil, fmt.Errorf("zip payload: entry %d is %q, want %q", i, f.Name, EntryNames[i])
		}
		if len(f.Data) == 0 {
			return nil, fmt.Errorf("zip payload: entry %s is empty", f.Name)
		}
		fw, err := zw.CreateHeader(&zip.FileHeader{
			Name:     f.Name,
			Method:   zip.Deflate,
			Modified: fixedModTime,
		})
		if err != nil {
			_ = zw.Close()
			return nil, fmt.Errorf("write payload entry %s: %w", f.Name, err)
		}
		if _, err := fw.Write(f.Data); err != nil {
			_ = zw.Close()
			return nil, fmt.Errorf("write payload entry %s: %w", f.Name, err)
		}
	}
	if err := zw.Close(); err != nil {
		return nil, fmt.Errorf("finish payload zip: %w", err)
	}
	return buf.Bytes(), nil
}

// Assemble appends zipBytes and the trailer to stub. It rejects an empty stub,
// an empty payload, and a stub that already carries a host payload.
func Assemble(stub, zipBytes []byte) ([]byte, error) {
	if len(stub) == 0 {
		return nil, errors.New("setup stub is empty")
	}
	if HasPayload(stub) {
		return nil, errors.New("setup stub already has a payload (use a clean stub build)")
	}
	if len(zipBytes) == 0 {
		return nil, errors.New("payload zip is empty")
	}
	var out bytes.Buffer
	out.Grow(len(stub) + len(zipBytes) + TrailerLen)
	out.Write(stub)
	out.Write(zipBytes)
	tr := Trailer(uint64(len(zipBytes)))
	out.Write(tr[:])
	return out.Bytes(), nil
}

// ManifestFile records one payload entry in the manifest.
type ManifestFile struct {
	Name   string `json:"name"`
	SHA256 string `json:"sha256"`
}

// Manifest describes a packaged host installer.
type Manifest struct {
	Name            string         `json:"name"`
	Version         string         `json:"version"`
	Files           []ManifestFile `json:"files"`
	InstallerSHA256 string         `json:"installer_sha256"`
}

// NewManifest builds the manifest for an assembled installer.
func NewManifest(version string, installer []byte, files []File) Manifest {
	m := Manifest{
		Name:            ProductName,
		Version:         version,
		InstallerSHA256: SHA256Hex(installer),
	}
	for _, f := range files {
		m.Files = append(m.Files, ManifestFile{
			Name:   f.Name,
			SHA256: SHA256Hex(f.Data),
		})
	}
	return m
}

// JSON renders the manifest as indented JSON with a trailing newline.
func (m Manifest) JSON() ([]byte, error) {
	raw, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return nil, err
	}
	return append(raw, '\n'), nil
}

// Asset kinds in latest.json. They are the same strings the update checker
// (internal/update) accepts.
const (
	KindPlatformInstaller = "platform-installer"
	KindAgent             = "agent"
	KindControld          = "controld"
)

// Asset is one per-OS/arch release file listed in latest.json. Name is a plain
// release asset file name; clients resolve it next to latest.json.
type Asset struct {
	OS     string `json:"os"`
	Arch   string `json:"arch"`
	Kind   string `json:"kind"`
	Name   string `json:"name"`
	SHA256 string `json:"sha256"`
}

// NewAsset describes the release file name whose bytes are data.
func NewAsset(goos, goarch, kind, name string, data []byte) Asset {
	return Asset{OS: goos, Arch: goarch, Kind: kind, Name: name, SHA256: SHA256Hex(data)}
}

// validate checks the fields a client relies on to select and fetch the asset.
func (a Asset) validate() error {
	switch a.Kind {
	case KindPlatformInstaller, KindAgent, KindControld:
	default:
		return fmt.Errorf("asset %q: unknown kind %q", a.Name, a.Kind)
	}
	if a.OS == "" || a.Arch == "" || a.OS != strings.ToLower(a.OS) || a.Arch != strings.ToLower(a.Arch) {
		return fmt.Errorf("asset %q: os and arch must be non-empty and lowercase", a.Name)
	}
	if a.Name == "" || a.Name == "." || a.Name == ".." || path.Base(a.Name) != a.Name || strings.ContainsAny(a.Name, `/\`) {
		return fmt.Errorf("asset %q: name must be a plain file name", a.Name)
	}
	if len(a.SHA256) != sha256.Size*2 {
		return fmt.Errorf("asset %q: sha256 must be %d hex digits", a.Name, sha256.Size*2)
	}
	return nil
}

// Latest is the update descriptor published next to the installer. Its
// installer and manifest names are release assets. The first four fields are
// the original (Windows installer) schema that old clients read; Assets is
// additive and lists every per-OS/arch file.
type Latest struct {
	Version   string  `json:"version"`
	Installer string  `json:"installer"`
	SHA256    string  `json:"sha256"`
	Manifest  string  `json:"manifest"`
	Assets    []Asset `json:"assets,omitempty"`
}

// NewLatest builds the update descriptor for an assembled installer. The
// Windows installer is also listed as a platform-installer asset.
func NewLatest(version string, installer []byte, installerName, manifestName string) Latest {
	return Latest{
		Version:   version,
		Installer: installerName,
		SHA256:    SHA256Hex(installer),
		Manifest:  manifestName,
		Assets:    []Asset{NewAsset("windows", "amd64", KindPlatformInstaller, installerName, installer)},
	}
}

// AppendAssets adds assets to an existing latest.json and returns the new
// compact JSON. Every asset must be valid and each (os, arch, kind) may appear
// once; on any error nothing is returned.
func AppendAssets(latestJSON []byte, assets []Asset) ([]byte, error) {
	var l Latest
	if err := json.Unmarshal(latestJSON, &l); err != nil {
		return nil, fmt.Errorf("parse latest.json: %w", err)
	}
	type slot struct{ os, arch, kind string }
	taken := map[slot]bool{}
	for _, a := range l.Assets {
		taken[slot{a.OS, a.Arch, a.Kind}] = true
	}
	for _, a := range assets {
		if err := a.validate(); err != nil {
			return nil, err
		}
		s := slot{a.OS, a.Arch, a.Kind}
		if taken[s] {
			return nil, fmt.Errorf("asset %s/%s/%s is already listed", a.OS, a.Arch, a.Kind)
		}
		taken[s] = true
		l.Assets = append(l.Assets, a)
	}
	return l.JSON()
}

// JSON renders the update descriptor as compact JSON.
func (l Latest) JSON() ([]byte, error) {
	return json.Marshal(l)
}

// SHA256Hex returns the lowercase hex sha256 of data.
func SHA256Hex(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

// ChecksumLine formats a sha256sum-compatible line for filename.
func ChecksumLine(sum, filename string) string {
	return sum + "  " + filename + "\n"
}
