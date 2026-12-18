package main

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/x509"
	"encoding/base64"
	"encoding/pem"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/update"
)

func writeFile(t *testing.T, path string, data []byte) {
	t.Helper()
	if err := os.WriteFile(path, data, 0o644); err != nil {
		t.Fatalf("write %s: %v", path, err)
	}
}

// ephemeralKey returns a base64 PKCS8 PEM signing key in the shape of the
// release secret, plus its public key.
func ephemeralKey(t *testing.T) (string, ed25519.PublicKey) {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	der, err := x509.MarshalPKCS8PrivateKey(priv)
	if err != nil {
		t.Fatalf("marshal PKCS8: %v", err)
	}
	pemBytes := pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: der})
	return base64.StdEncoding.EncodeToString(pemBytes), pub
}

func unsetenv(t *testing.T, name string) {
	t.Helper()
	old, ok := os.LookupEnv(name)
	if err := os.Unsetenv(name); err != nil {
		t.Fatalf("unset %s: %v", name, err)
	}
	t.Cleanup(func() {
		if ok {
			_ = os.Setenv(name, old)
		}
	})
}

func TestSignWritesEnvelope(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	payload := []byte(`{"version":"1.2.3","installer":"setup.exe"}`)
	writeFile(t, latestPath, payload)

	key, pub := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)

	if err := run([]string{"-latest", latestPath}, io.Discard, io.Discard); err != nil {
		t.Fatalf("run sign: %v", err)
	}

	raw, err := os.ReadFile(latestPath + ".sig")
	if err != nil {
		t.Fatalf("read signature: %v", err)
	}
	if bytes.HasSuffix(raw, []byte("\n")) {
		t.Errorf("envelope has a trailing newline: %q", raw)
	}
	env, err := update.ParseEnvelope(raw)
	if err != nil {
		t.Fatalf("parse envelope: %v", err)
	}
	if env.KeyID != update.ReleaseKeyID {
		t.Errorf("key_id = %q, want %q", env.KeyID, update.ReleaseKeyID)
	}
	if err := update.Verify(pub, update.ReleaseKeyID, payload, env); err != nil {
		t.Errorf("verify envelope: %v", err)
	}
}

func TestSignCustomSigPath(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	sigPath := filepath.Join(dir, "custom.sig")
	writeFile(t, latestPath, []byte(`{"version":"1.2.3"}`))

	key, _ := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)

	if err := run([]string{"-latest", latestPath, "-sig", sigPath}, io.Discard, io.Discard); err != nil {
		t.Fatalf("run sign: %v", err)
	}
	if _, err := os.Stat(sigPath); err != nil {
		t.Errorf("custom signature path not written: %v", err)
	}
}

func TestSignFailsClosed(t *testing.T) {
	pemBytes := func(typ string, der []byte) string {
		return base64.StdEncoding.EncodeToString(pem.EncodeToMemory(&pem.Block{Type: typ, Bytes: der}))
	}
	cases := []struct {
		name string
		set  func(t *testing.T)
	}{
		{"missing key", func(t *testing.T) { unsetenv(t, "SQLAUDIT_UPDATE_SIGNING_KEY") }},
		{"empty key", func(t *testing.T) { t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", "") }},
		{"invalid base64", func(t *testing.T) { t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", "not base64!!") }},
		{"not PEM", func(t *testing.T) {
			t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", base64.StdEncoding.EncodeToString([]byte("not a pem")))
		}},
		{"wrong PEM type", func(t *testing.T) {
			t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", pemBytes("PUBLIC KEY", []byte("garbage")))
		}},
		{"invalid PKCS8", func(t *testing.T) {
			t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", pemBytes("PRIVATE KEY", []byte("garbage")))
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			latestPath := filepath.Join(dir, "latest.json")
			writeFile(t, latestPath, []byte(`{"version":"1.2.3"}`))
			tc.set(t)
			err := run([]string{"-latest", latestPath}, io.Discard, io.Discard)
			if err == nil {
				t.Fatalf("run accepted %s", tc.name)
			}
			if value, ok := os.LookupEnv("SQLAUDIT_UPDATE_SIGNING_KEY"); ok && value != "" && strings.Contains(err.Error(), value) {
				t.Errorf("error leaks the key value: %v", err)
			}
			if _, statErr := os.Stat(latestPath + ".sig"); statErr == nil {
				t.Errorf("signature written despite %s", tc.name)
			}
		})
	}
}

func TestVerifyUsesEmbeddedReleaseKey(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	payload := []byte(`{"version":"1.2.3"}`)
	writeFile(t, latestPath, payload)

	key, _ := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)
	if err := run([]string{"-latest", latestPath}, io.Discard, io.Discard); err != nil {
		t.Fatalf("run sign: %v", err)
	}

	// The envelope is valid for the ephemeral key, but -verify must check the
	// embedded release key, so this signature is rejected.
	err := run([]string{"-latest", latestPath, "-verify"}, io.Discard, io.Discard)
	if err == nil {
		t.Fatal("-verify accepted a signature that does not belong to the release key")
	}
}

func TestVerifyRejectsBadEnvelopes(t *testing.T) {
	validSig := base64.StdEncoding.EncodeToString(make([]byte, ed25519.SignatureSize))
	cases := []struct {
		name string
		sig  string
	}{
		{"unknown key_id", `{"key_id":"unknown","signature":"` + validSig + `"}`},
		{"malformed envelope", `{"key_id":"` + update.ReleaseKeyID + `"}`},
		{"invalid base64", `{"key_id":"` + update.ReleaseKeyID + `","signature":"!!!"}`},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			latestPath := filepath.Join(dir, "latest.json")
			writeFile(t, latestPath, []byte(`{"version":"1.2.3"}`))
			writeFile(t, latestPath+".sig", []byte(tc.sig))
			if err := run([]string{"-latest", latestPath, "-verify"}, io.Discard, io.Discard); err == nil {
				t.Fatalf("-verify accepted %s", tc.name)
			}
		})
	}
}

func TestVerifyMissingSignature(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	writeFile(t, latestPath, []byte(`{"version":"1.2.3"}`))
	if err := run([]string{"-latest", latestPath, "-verify"}, io.Discard, io.Discard); err == nil {
		t.Fatal("-verify accepted a missing signature")
	}
}

func TestLatestRequired(t *testing.T) {
	if err := run(nil, io.Discard, io.Discard); err == nil {
		t.Fatal("run accepted a missing -latest")
	}
}
