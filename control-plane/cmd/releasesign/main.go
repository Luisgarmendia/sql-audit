// Command releasesign signs latest.json with the release ed25519 key or
// verifies latest.json.sig against the embedded release public key. With
// -changelog it validates the release notes, writes the release body or adds
// the notes to latest.json before signing.
package main

import (
	"crypto/ed25519"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"strings"
	"time"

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
	latestPath := fs.String("latest", "", "latest.json update descriptor path (required to sign or verify)")
	sigPath := fs.String("sig", "", "signature envelope path (default <latest>.sig)")
	keyEnv := fs.String("key-env", "SQLAUDIT_UPDATE_SIGNING_KEY", "environment variable holding the base64 PKCS8 ed25519 signing key")
	keyID := fs.String("key-id", update.ReleaseKeyID, "key id recorded in the envelope")
	verifyOnly := fs.Bool("verify", false, "verify an existing envelope against the embedded release key instead of signing")
	changelog := fs.String("changelog", "", "CHANGELOG.md to validate; with -latest, add its notes to the descriptor (no signing)")
	relVersion := fs.String("version", "", "with -changelog: require the section of this version")
	bodyPath := fs.String("body", "", "with -changelog and -version: write the release body to this file")
	previous := fs.String("previous", "", "with -body: preceding tag for the compare link")
	updateSignatures := fs.Bool("update-signatures", false, "with -latest: add the signed installer and agent update descriptors")
	installerPath := fs.String("installer", "", "with -update-signatures: platform installer file to sign")
	expiresFlag := fs.String("expires", "", "with -latest: RFC3339 UTC expiry to embed (default 30 days ahead)")
	nextKeyID := fs.String("next-key-id", "", "with -latest: key id of the next signing key to embed")
	nextPublicKey := fs.String("next-public-key", "", "with -latest: base64 raw Ed25519 public key of the next signing key")
	var agentSpecs []string
	fs.Func("agent", "with -update-signatures: os/arch=path of a raw or packaged agent binary (repeatable)", func(v string) error {
		agentSpecs = append(agentSpecs, v)
		return nil
	})
	if err := fs.Parse(args); err != nil {
		return err
	}
	if *updateSignatures {
		if *changelog != "" || *verifyOnly {
			return errors.New("-update-signatures cannot be combined with -changelog or -verify")
		}
		if *latestPath == "" {
			return errors.New("-update-signatures needs -latest")
		}
		if err := addUpdateSignatures(*latestPath, *installerPath, agentSpecs, *keyEnv, *keyID, *expiresFlag, *nextKeyID, *nextPublicKey, stdout); err != nil {
			return err
		}
		return nil
	}
	if *changelog != "" {
		if *verifyOnly {
			return errors.New("-changelog cannot be combined with -verify")
		}
		return releaseNotes(*changelog, *latestPath, *relVersion, *previous, *bodyPath, stdout)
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
		if err := validatePayloadExpiry(payload, time.Now().UTC()); err != nil {
			return err
		}
		fmt.Fprintf(stdout, "verified: %s\n", *latestPath)
		return nil
	}
	if err := signLatest(*latestPath, sig, *keyEnv, *keyID, *expiresFlag, *nextKeyID, *nextPublicKey, time.Now().UTC()); err != nil {
		return err
	}
	fmt.Fprintf(stdout, "signed: %s\n", sig)
	return nil
}

// releaseNotes handles -changelog. latest.json is rewritten only after the
// whole changelog and its section for the released version are valid.
func releaseNotes(changelog, latestPath, relVersion, previous, bodyPath string, stdout io.Writer) error {
	data, err := os.ReadFile(changelog)
	if err != nil {
		return fmt.Errorf("read changelog: %w", err)
	}
	releases, err := update.ParseChangelog(data)
	if err != nil {
		return err
	}
	if relVersion != "" {
		body, err := update.ReleaseBody(releases, relVersion, previous)
		if err != nil {
			return err
		}
		if bodyPath != "" {
			if err := os.WriteFile(bodyPath, []byte(body), 0o644); err != nil {
				return fmt.Errorf("write release body: %w", err)
			}
		}
	} else if bodyPath != "" {
		return errors.New("-body needs -version")
	}
	if latestPath != "" {
		if err := addNotes(latestPath, releases); err != nil {
			return err
		}
	}
	fmt.Fprintf(stdout, "changelog ok: %d versions\n", len(releases))
	return nil
}

// addNotes sets the "notes" member of latest.json and keeps every other one.
func addNotes(latestPath string, releases []update.Release) error {
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		return fmt.Errorf("read latest descriptor: %w", err)
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		return fmt.Errorf("parse latest.json: %w", err)
	}
	var v string
	if err := json.Unmarshal(doc["version"], &v); err != nil {
		return fmt.Errorf("parse latest.json version: %w", err)
	}
	if doc["notes"], err = update.MarshalNotes(releases, v); err != nil {
		return err
	}
	out, err := json.Marshal(doc)
	if err != nil {
		return fmt.Errorf("encode latest.json: %w", err)
	}
	if err := os.WriteFile(latestPath, out, 0o644); err != nil {
		return fmt.Errorf("write latest descriptor: %w", err)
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
