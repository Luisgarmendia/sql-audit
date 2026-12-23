package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/sqlaudit/control-plane/internal/archive"
)

// verifyArchiveCommand implements "controld verify-archive <dir> --public-key
// <pem>": it verifies every manifest signature, key id, file hash and row
// count under dir offline (no database or data directory needed), prints one
// line per file set and fails when any of them does not verify.
func verifyArchiveCommand(args []string, out io.Writer) error {
	fs := flag.NewFlagSet("verify-archive", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	pubPath := fs.String("public-key", "", "path of the archive signing public key PEM (from GET /api/settings/archive/public-key)")
	fs.Usage = func() {}
	var dirs []string
	rest := args
	for {
		if err := fs.Parse(rest); err != nil {
			return fmt.Errorf("%w\nusage: controld verify-archive <dir> --public-key <pem>", err)
		}
		if fs.NArg() == 0 {
			break
		}
		dirs = append(dirs, fs.Arg(0)) // flags may follow the directory
		rest = fs.Args()[1:]
	}
	if len(dirs) != 1 || *pubPath == "" {
		return errors.New("usage: controld verify-archive <dir> --public-key <pem>")
	}
	pemBytes, err := os.ReadFile(*pubPath)
	if err != nil {
		return fmt.Errorf("read public key: %w", err)
	}
	pub, err := archive.ParsePublicKeyPEM(pemBytes)
	if err != nil {
		return fmt.Errorf("public key %s: %w", *pubPath, err)
	}
	dir := dirs[0]
	if info, err := os.Stat(dir); err != nil || !info.IsDir() {
		return fmt.Errorf("%s is not a readable folder", dir)
	}
	manifests, orphans, err := scanArchiveDir(dir)
	if err != nil {
		return err
	}
	if len(manifests) == 0 && len(orphans) == 0 {
		return fmt.Errorf("no archive manifests found under %s", dir)
	}
	failed := 0
	for _, path := range manifests {
		m, verr := archive.VerifyManifestFile(path, pub)
		rel := relPath(dir, path)
		if verr != nil {
			failed++
			fmt.Fprintf(out, "FAIL  %s: %v\n", rel, verr)
			continue
		}
		fmt.Fprintf(out, "OK    %s day=%s segment=%d rows=%d sha256=%s key=%s\n", rel, m.Day, m.Segment, m.RowCount, m.SHA256, m.KeyID)
	}
	for _, o := range orphans {
		failed++
		fmt.Fprintf(out, "FAIL  %s: %s\n", relPath(dir, o.path), o.reason)
	}
	total := len(manifests) + len(orphans)
	fmt.Fprintf(out, "%d archive file sets checked, %d ok, %d failed\n", total, total-failed, failed)
	if failed > 0 {
		return fmt.Errorf("%d of %d archive file sets failed verification", failed, total)
	}
	return nil
}

type archiveOrphan struct{ path, reason string }

// scanArchiveDir lists the manifests under dir and the data or signature files
// that have no manifest (a manifest deleted or never copied counts as a
// failure: the data it covered cannot be verified).
func scanArchiveDir(dir string) (manifests []string, orphans []archiveOrphan, err error) {
	haveManifest := map[string]bool{}
	var others []string
	err = filepath.WalkDir(dir, func(path string, d fs.DirEntry, werr error) error {
		if werr != nil {
			return werr
		}
		if d.IsDir() {
			return nil
		}
		name := d.Name()
		switch {
		case strings.HasSuffix(name, ".manifest.json"):
			manifests = append(manifests, path)
			haveManifest[strings.TrimSuffix(path, ".manifest.json")] = true
		case strings.HasSuffix(name, ".jsonl.gz"), strings.HasSuffix(name, ".manifest.sig"):
			others = append(others, path)
		}
		return nil
	})
	if err != nil {
		return nil, nil, fmt.Errorf("scan %s: %w", dir, err)
	}
	for _, path := range others {
		base := strings.TrimSuffix(strings.TrimSuffix(path, ".jsonl.gz"), ".manifest.sig")
		if !haveManifest[base] {
			orphans = append(orphans, archiveOrphan{path: path, reason: "no manifest for this file"})
		}
	}
	sort.Strings(manifests)
	sort.Slice(orphans, func(i, j int) bool { return orphans[i].path < orphans[j].path })
	return manifests, orphans, nil
}

func relPath(dir, path string) string {
	if rel, err := filepath.Rel(dir, path); err == nil {
		return rel
	}
	return path
}
