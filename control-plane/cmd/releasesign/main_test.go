package main

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/packhost"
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
	payload, err = os.ReadFile(latestPath)
	if err != nil {
		t.Fatalf("read signed descriptor: %v", err)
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

func makeTestInstaller(t *testing.T, agent []byte) []byte {
	t.Helper()
	pub, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	_ = pub
	files := []packhost.File{
		{Name: "controld.exe", Data: []byte("controld")},
		{Name: "sql-audit-desktop.exe", Data: []byte("desktop")},
		{Name: "sqlaudit-tui.exe", Data: []byte("tui")},
		{Name: "agent-bin/agent-bin.exe", Data: agent},
		{Name: "agent-bin/sqlaudit-agent-setup.exe", Data: []byte("agent-setup")},
	}
	zipBytes, err := packhost.BuildZip(files)
	if err != nil {
		t.Fatal(err)
	}
	installer, err := packhost.Assemble([]byte("MZ-stub"), zipBytes)
	if err != nil {
		t.Fatal(err)
	}
	return installer
}

func makeTestAgentTarball(t *testing.T, version string, agent []byte) []byte {
	t.Helper()
	var buf bytes.Buffer
	gz := gzip.NewWriter(&buf)
	tw := tar.NewWriter(gz)
	name := "sqlaudit-agent-" + version + "-linux-amd64/agent-bin"
	if err := tw.WriteHeader(&tar.Header{Name: name, Mode: 0o755, Size: int64(len(agent)), Typeflag: tar.TypeReg}); err != nil {
		t.Fatal(err)
	}
	if _, err := tw.Write(agent); err != nil {
		t.Fatal(err)
	}
	if err := tw.Close(); err != nil {
		t.Fatal(err)
	}
	if err := gz.Close(); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func TestUpdateSignaturesAddsInstallerAndAgentDescriptors(t *testing.T) {
	dir := t.TempDir()
	installerName := "sqlaudit-platform-setup-1.2.3.exe"
	installerAgent := []byte("windows agent binary")
	linuxAgent := []byte("linux agent binary")
	installer := makeTestInstaller(t, installerAgent)
	installerPath := filepath.Join(dir, installerName)
	writeFile(t, installerPath, installer)
	tarballPath := filepath.Join(dir, "sqlaudit-agent-1.2.3-linux-amd64.tar.gz")
	writeFile(t, tarballPath, makeTestAgentTarball(t, "1.2.3", linuxAgent))
	latestPath := filepath.Join(dir, "latest.json")
	descriptor := `{"version":"1.2.3","installer":"` + installerName + `","sha256":"` + packhost.SHA256Hex(installer) + `","manifest":"m.json"}`
	writeFile(t, latestPath, []byte(descriptor))

	key, pub := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)
	err := run([]string{
		"-update-signatures", "-latest", latestPath,
		"-installer", installerPath,
		"-agent", "windows/amd64=" + installerPath,
		"-agent", "linux/amd64=" + tarballPath,
	}, io.Discard, io.Discard)
	if err != nil {
		t.Fatalf("run: %v", err)
	}
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		t.Fatal(err)
	}
	var got struct {
		Version            string                        `json:"version"`
		InstallerSignature *update.ArtifactSignature     `json:"installer_signature"`
		AgentUpdates       []update.AgentUpdateSignature `json:"agent_updates"`
	}
	if err := json.Unmarshal(raw, &got); err != nil {
		t.Fatalf("decode %s: %v", raw, err)
	}
	if got.InstallerSignature == nil {
		t.Fatalf("missing installer_signature: %s", raw)
	}
	if got.InstallerSignature.Size != uint64(len(installer)) || got.InstallerSignature.SHA256 != packhost.SHA256Hex(installer) {
		t.Fatalf("installer signature = %+v", got.InstallerSignature)
	}
	if err := got.InstallerSignature.Verify(pub, update.ReleaseKeyID); err != nil {
		t.Fatalf("installer signature invalid: %v", err)
	}
	if len(got.AgentUpdates) != 2 {
		t.Fatalf("agent_updates = %+v, want 2", got.AgentUpdates)
	}
	want := map[string][]byte{"windows/amd64": installerAgent, "linux/amd64": linuxAgent}
	for _, a := range got.AgentUpdates {
		body, ok := want[a.OS+"/"+a.Arch]
		if !ok {
			t.Fatalf("unexpected agent update %+v", a)
		}
		if a.Version != "1.2.3" || a.Size != uint64(len(body)) || a.SHA256 != packhost.SHA256Hex(body) {
			t.Errorf("%s/%s descriptor = %+v", a.OS, a.Arch, a)
		}
		if err := a.Verify(pub, update.ReleaseKeyID); err != nil {
			t.Errorf("%s/%s signature invalid: %v", a.OS, a.Arch, err)
		}
	}
}

func TestUpdateSignaturesFailsClosedWithoutChangingLatest(t *testing.T) {
	dir := t.TempDir()
	installerName := "sqlaudit-platform-setup-1.2.3.exe"
	installer := makeTestInstaller(t, []byte("agent"))
	installerPath := filepath.Join(dir, installerName)
	writeFile(t, installerPath, installer)
	latestPath := filepath.Join(dir, "latest.json")
	original := `{"version":"1.2.3","installer":"` + installerName + `","sha256":"` + strings.Repeat("0", 64) + `","manifest":"m.json"}`
	writeFile(t, latestPath, []byte(original))
	key, _ := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)
	if err := run([]string{"-update-signatures", "-latest", latestPath, "-installer", installerPath}, io.Discard, io.Discard); err == nil {
		t.Fatal("signed a mismatching installer")
	}
	after, _ := os.ReadFile(latestPath)
	if string(after) != original {
		t.Fatalf("latest.json changed after a failed run: %s", after)
	}
	cleanPath := filepath.Join(dir, "clean.json")
	writeFile(t, cleanPath, []byte(original))
	unsetenv(t, "SQLAUDIT_UPDATE_SIGNING_KEY")
	if err := run([]string{"-update-signatures", "-latest", cleanPath, "-agent", "linux/amd64=" + installerPath}, io.Discard, io.Discard); err == nil {
		t.Fatal("signed without a signing key")
	}
}

func TestSignEmbedsExpiresAndNextKeyAndKeepsSignatureVerifiable(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	writeFile(t, latestPath, []byte(`{"version":"1.2.3","installer":"setup.exe"}`))
	key, pub := ephemeralKey(t)
	nextPub, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	nextPubB64 := base64.StdEncoding.EncodeToString(nextPub)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)

	expires := "2030-01-02T03:04:05Z"
	if err := run([]string{
		"-latest", latestPath,
		"-expires", expires,
		"-next-key-id", "next-release-key",
		"-next-public-key", nextPubB64,
	}, io.Discard, io.Discard); err != nil {
		t.Fatalf("run sign: %v", err)
	}
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		t.Fatal(err)
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("decode latest.json: %v", err)
	}
	var gotExpires string
	if err := json.Unmarshal(doc["expires"], &gotExpires); err != nil || gotExpires != expires {
		t.Fatalf("expires = %q (%v), want %q", gotExpires, err, expires)
	}
	var next update.NextKey
	if err := json.Unmarshal(doc["next_key"], &next); err != nil {
		t.Fatalf("decode next_key: %v", err)
	}
	if next.KeyID != "next-release-key" || next.PublicKey != nextPubB64 {
		t.Fatalf("next_key = %+v", next)
	}
	sigRaw, err := os.ReadFile(latestPath + ".sig")
	if err != nil {
		t.Fatal(err)
	}
	env, err := update.ParseEnvelope(sigRaw)
	if err != nil {
		t.Fatalf("parse envelope: %v", err)
	}
	if err := update.Verify(pub, update.ReleaseKeyID, raw, env); err != nil {
		t.Fatalf("signature does not cover expires/next_key: %v", err)
	}
	if err := run([]string{"-latest", latestPath, "-verify"}, io.Discard, io.Discard); err == nil {
		t.Fatal("-verify accepted an ephemeral-key signature against the embedded release key")
	}
}

func TestSignDefaultsExpiresToThirtyDaysAhead(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	writeFile(t, latestPath, []byte(`{"version":"1.2.3"}`))
	key, _ := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)
	before := time.Now().UTC()
	if err := run([]string{"-latest", latestPath}, io.Discard, io.Discard); err != nil {
		t.Fatalf("run sign: %v", err)
	}
	after := time.Now().UTC()
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		t.Fatal(err)
	}
	var doc struct {
		Expires string `json:"expires"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("decode latest.json: %v", err)
	}
	got, err := time.Parse(time.RFC3339, doc.Expires)
	if err != nil {
		t.Fatalf("expires %q is not RFC3339: %v", doc.Expires, err)
	}
	min := before.Add(30*24*time.Hour - time.Minute)
	max := after.Add(30*24*time.Hour + time.Minute)
	if got.Before(min) || got.After(max) {
		t.Fatalf("expires = %v, want about 30 days ahead of %v", got, before)
	}
}

func TestSignRejectsInvalidNextKeyOrExpiresWithoutChangingLatest(t *testing.T) {
	dir := t.TempDir()
	latestPath := filepath.Join(dir, "latest.json")
	original := `{"version":"1.2.3"}`
	writeFile(t, latestPath, []byte(original))
	key, _ := ephemeralKey(t)
	t.Setenv("SQLAUDIT_UPDATE_SIGNING_KEY", key)
	validNext, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	cases := [][]string{
		{"-next-key-id", "next-key"},
		{"-next-public-key", base64.StdEncoding.EncodeToString(validNext)},
		{"-next-key-id", "next-key", "-next-public-key", base64.StdEncoding.EncodeToString([]byte("short"))},
		{"-expires", "not-rfc3339"},
	}
	for _, flags := range cases {
		args := append([]string{"-latest", latestPath}, flags...)
		if err := run(args, io.Discard, io.Discard); err == nil {
			t.Fatalf("run accepted invalid flags %v", flags)
		}
		after, _ := os.ReadFile(latestPath)
		if string(after) != original {
			t.Fatalf("latest.json changed after rejected flags %v: %s", flags, after)
		}
		if _, err := os.Stat(latestPath + ".sig"); err == nil {
			t.Fatalf("signature written after rejected flags %v", flags)
		}
	}
}
