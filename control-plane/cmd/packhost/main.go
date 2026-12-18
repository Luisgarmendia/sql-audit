// Command packhost assembles the host installer:
// `<stub exe><deterministic zip><u64 LE length><"SQLAUPT1">`.
package main

import (
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"

	"github.com/sqlaudit/control-plane/internal/packhost"
)

func main() {
	if err := run(os.Args[1:], os.Stdout, os.Stderr); err != nil {
		fmt.Fprintln(os.Stderr, "packhost:", err)
		os.Exit(1)
	}
}

func run(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("packhost", flag.ContinueOnError)
	fs.SetOutput(stderr)
	setup := fs.String("setup", "", "platform setup stub executable (required)")
	out := fs.String("out", "", "output installer path (required)")
	version := fs.String("version", packhost.DefaultVersion, "installer version recorded in the manifest")
	controld := fs.String("controld", "control-plane/dist/controld.exe", "controld executable")
	desktop := fs.String("desktop", "desktop/target/release/sql-audit-desktop.exe", "desktop console executable")
	agent := fs.String("agent", "agent/target/release/agent-bin.exe", "agent executable")
	agentSetup := fs.String("agent-setup", "desktop/target/release/sqlaudit-agent-setup.exe", "agent setup stub executable")
	manifestPath := fs.String("manifest", "", "manifest JSON path (default <out>.manifest.json)")
	latestPath := fs.String("latest", "", "latest.json update descriptor path (optional)")
	if err := fs.Parse(args); err != nil {
		return err
	}
	if *setup == "" || *out == "" {
		return fmt.Errorf("both -setup and -out are required")
	}

	files, err := packhost.Collect(packhost.Sources{
		ControlD:   *controld,
		Desktop:    *desktop,
		Agent:      *agent,
		AgentSetup: *agentSetup,
	})
	if err != nil {
		return err
	}
	stub, err := os.ReadFile(*setup)
	if err != nil {
		return fmt.Errorf("read setup stub: %w", err)
	}
	zipBytes, err := packhost.BuildZip(files)
	if err != nil {
		return err
	}
	installer, err := packhost.Assemble(stub, zipBytes)
	if err != nil {
		return err
	}

	if err := os.MkdirAll(filepath.Dir(*out), 0o755); err != nil {
		return fmt.Errorf("create output directory: %w", err)
	}
	if err := os.WriteFile(*out, installer, 0o755); err != nil {
		return fmt.Errorf("write installer: %w", err)
	}

	sum := packhost.SHA256Hex(installer)
	base := filepath.Base(*out)
	checksumPath := *out + ".sha256"
	if err := os.WriteFile(checksumPath, []byte(packhost.ChecksumLine(sum, base)), 0o644); err != nil {
		return fmt.Errorf("write checksum file: %w", err)
	}

	mPath := *manifestPath
	if mPath == "" {
		mPath = baseWithoutExt(*out) + ".manifest.json"
	}
	m := packhost.NewManifest(*version, installer, files)
	manifestJSON, err := m.JSON()
	if err != nil {
		return fmt.Errorf("encode manifest: %w", err)
	}
	if err := os.MkdirAll(filepath.Dir(mPath), 0o755); err != nil {
		return fmt.Errorf("create manifest directory: %w", err)
	}
	if err := os.WriteFile(mPath, manifestJSON, 0o644); err != nil {
		return fmt.Errorf("write manifest: %w", err)
	}

	if *latestPath != "" {
		latestJSON, err := packhost.NewLatest(*version, installer, base, filepath.Base(mPath)).JSON()
		if err != nil {
			return fmt.Errorf("encode latest descriptor: %w", err)
		}
		if err := os.MkdirAll(filepath.Dir(*latestPath), 0o755); err != nil {
			return fmt.Errorf("create latest directory: %w", err)
		}
		if err := os.WriteFile(*latestPath, latestJSON, 0o644); err != nil {
			return fmt.Errorf("write latest descriptor: %w", err)
		}
	}

	fmt.Fprintf(stdout, "path: %s\n", *out)
	fmt.Fprintf(stdout, "size: %d\n", len(installer))
	fmt.Fprintf(stdout, "sha256: %s\n", sum)
	for _, f := range files {
		fmt.Fprintf(stdout, "entry %s: size=%d sha256=%s\n", f.Name, len(f.Data), packhost.SHA256Hex(f.Data))
	}
	fmt.Fprintf(stdout, "manifest: %s\n", mPath)
	fmt.Fprintf(stdout, "checksum: %s\n", checksumPath)
	if *latestPath != "" {
		fmt.Fprintf(stdout, "latest: %s\n", *latestPath)
	}
	return nil
}

func baseWithoutExt(path string) string {
	ext := filepath.Ext(path)
	if ext == "" {
		return path
	}
	return path[:len(path)-len(ext)]
}
