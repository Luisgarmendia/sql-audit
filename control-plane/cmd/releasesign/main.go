// Command releasesign signs latest.json with the release ed25519 key or
// verifies latest.json.sig against the embedded release public key.
package main

import (
	"crypto/ed25519"
	"crypto/x509"
	"encoding/base64"
	"encoding/pem"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"strings"

	"github.com/sqlaudit/control-plane/internal/update"
)

func main() {
	if err := run(os.Args[1:], os.Stdout, os.Stderr); err != nil {
		fmt.Fprintln(os.Stderr, "releasesign:", err)
		os.Exit(1)
	}
}

func run(args []string, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("releasesign", flag.ContinueOnError)
	fs.SetOutput(stderr)
	latestPath := fs.String("latest", "", "latest.json update descriptor path (required)")
	sigPath := fs.String("sig", "", "signature envelope path (default <latest>.sig)")
	keyEnv := fs.String("key-env", "SQLAUDIT_UPDATE_SIGNING_KEY", "environment variable holding the base64 PKCS8 ed25519 signing key")
	keyID := fs.String("key-id", update.ReleaseKeyID, "key id recorded in the envelope")
	verifyOnly := fs.Bool("verify", false, "verify an existing envelope against the embedded release key instead of signing")
	if err := fs.Parse(args); err != nil {
		return err
	}
	if *latestPath == "" {
		return errors.New("-latest is required")
	}
	sig := *sigPath
	if sig == "" {
		sig = *latestPath + ".sig"
	}
	payload, err := os.ReadFile(*latestPath)
	if err != nil {
		return fmt.Errorf("read latest descriptor: %w", err)
	}
	if *verifyOnly {
		if err := verify(payload, sig, *keyID); err != nil {
			return err
		}
		fmt.Fprintf(stdout, "verified: %s\n", *latestPath)
		return nil
	}
	if err := sign(payload, sig, *keyEnv, *keyID); err != nil {
		return err
	}
	fmt.Fprintf(stdout, "signed: %s\n", sig)
	return nil
}

func sign(payload []byte, sigPath, keyEnv, keyID string) error {
	priv, err := signingKey(keyEnv)
	if err != nil {
		return err
	}
	env, err := update.Sign(priv, payload, keyID)
	if err != nil {
		return err
	}
	raw, err := env.JSON()
	if err != nil {
		return err
	}
	if err := os.WriteFile(sigPath, raw, 0o644); err != nil {
		return fmt.Errorf("write signature envelope: %w", err)
	}
	return nil
}

func signingKey(keyEnv string) (ed25519.PrivateKey, error) {
	encoded, ok := os.LookupEnv(keyEnv)
	if !ok {
		return nil, fmt.Errorf("signing key environment variable %s is not set", keyEnv)
	}
	encoded = strings.TrimSpace(encoded)
	if encoded == "" {
		return nil, fmt.Errorf("signing key environment variable %s is empty", keyEnv)
	}
	der, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		return nil, fmt.Errorf("signing key in %s is not valid base64: %w", keyEnv, err)
	}
	block, _ := pem.Decode(der)
	if block == nil {
		return nil, fmt.Errorf("signing key in %s is not a PEM document", keyEnv)
	}
	if block.Type != "PRIVATE KEY" {
		return nil, fmt.Errorf("signing key in %s has PEM type %q, want %q", keyEnv, block.Type, "PRIVATE KEY")
	}
	parsed, err := x509.ParsePKCS8PrivateKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("signing key in %s is not valid PKCS8: %w", keyEnv, err)
	}
	priv, ok := parsed.(ed25519.PrivateKey)
	if !ok {
		return nil, fmt.Errorf("signing key in %s is %T, want ed25519", keyEnv, parsed)
	}
	return priv, nil
}

func verify(payload []byte, sigPath, keyID string) error {
	raw, err := os.ReadFile(sigPath)
	if err != nil {
		return fmt.Errorf("read signature envelope: %w", err)
	}
	env, err := update.ParseEnvelope(raw)
	if err != nil {
		return err
	}
	pub, err := update.ReleasePublicKey()
	if err != nil {
		return err
	}
	return update.Verify(pub, keyID, payload, env)
}
