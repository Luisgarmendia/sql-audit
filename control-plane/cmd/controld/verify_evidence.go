package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"os"

	"github.com/sqlaudit/control-plane/internal/archive"
)

// verifyEvidenceCommand implements "controld verify-evidence <package.zip>
// --public-key <pem>". It verifies a signed evidence package offline.
func verifyEvidenceCommand(args []string, out io.Writer) error {
	fs := flag.NewFlagSet("verify-evidence", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	pubPath := fs.String("public-key", "", "path of the archive signing public key PEM (from GET /api/settings/archive/public-key)")
	fs.Usage = func() {}
	var files []string
	rest := args
	for {
		if err := fs.Parse(rest); err != nil {
			return fmt.Errorf("%w\nusage: controld verify-evidence <package.zip> --public-key <pem>", err)
		}
		if fs.NArg() == 0 {
			break
		}
		files = append(files, fs.Arg(0))
		rest = fs.Args()[1:]
	}
	if len(files) != 1 || *pubPath == "" {
		return errors.New("usage: controld verify-evidence <package.zip> --public-key <pem>")
	}
	pemBytes, err := os.ReadFile(*pubPath)
	if err != nil {
		return fmt.Errorf("read public key: %w", err)
	}
	pub, err := archive.ParsePublicKeyPEM(pemBytes)
	if err != nil {
		return fmt.Errorf("public key %s: %w", *pubPath, err)
	}
	m, err := archive.VerifyEvidenceFile(files[0], pub)
	if err != nil {
		fmt.Fprintf(out, "FAIL: %v\n", err)
		return err
	}
	fmt.Fprintf(out, "evidence ok: %d events first=%s last=%s sha256=%s key=%s\n",
		m.EventCount, m.FirstEventID, m.LastEventID, m.EventsSHA256, m.KeyID)
	return nil
}
