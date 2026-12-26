package update

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/hex"
	"strings"
	"testing"
)

// wantFingerprint is the sha256 of the release public key's SPKI DER.
const wantFingerprint = "23ef580ea40fdf0648fd4f65250093eaf5ccf0963e1bb10ef1530ce08eb58ebd"

func TestReleaseKeyFingerprint(t *testing.T) {
	if ReleaseKeyID != "sqlaudit-update-23ef580e" {
		t.Fatalf("ReleaseKeyID = %q, want %q", ReleaseKeyID, "sqlaudit-update-23ef580e")
	}
	pub, err := ReleasePublicKey()
	if err != nil {
		t.Fatalf("ReleasePublicKey: %v", err)
	}
	der, err := x509.MarshalPKIXPublicKey(pub)
	if err != nil {
		t.Fatalf("marshal SPKI: %v", err)
	}
	sum := sha256.Sum256(der)
	got := hex.EncodeToString(sum[:])
	if got != wantFingerprint {
		t.Errorf("SPKI sha256 = %s, want %s", got, wantFingerprint)
	}
	if !strings.Contains(ReleaseKeyID, got[:8]) {
		t.Errorf("ReleaseKeyID %q does not start with SPKI fingerprint prefix %s", ReleaseKeyID, got[:8])
	}
}

func TestEnvelopeJSONExact(t *testing.T) {
	sig := bytes.Repeat([]byte{0xab}, ed25519.SignatureSize)
	env := Envelope{KeyID: ReleaseKeyID, Signature: base64.StdEncoding.EncodeToString(sig)}
	raw, err := env.JSON()
	if err != nil {
		t.Fatalf("Envelope.JSON: %v", err)
	}
	want := `{"key_id":"sqlaudit-update-23ef580e","signature":"` +
		base64.StdEncoding.EncodeToString(sig) + `"}`
	if string(raw) != want {
		t.Errorf("envelope JSON = %s, want %s", raw, want)
	}
}

func TestSignAndVerify(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	payload := []byte(`{"version":"1.2.3"}`)
	env, err := Sign(priv, payload, "test-key")
	if err != nil {
		t.Fatalf("Sign: %v", err)
	}
	if env.KeyID != "test-key" {
		t.Errorf("envelope key_id = %q, want %q", env.KeyID, "test-key")
	}
	sig, err := base64.StdEncoding.DecodeString(env.Signature)
	if err != nil {
		t.Fatalf("decode signature: %v", err)
	}
	if len(sig) != ed25519.SignatureSize {
		t.Errorf("signature is %d bytes, want %d", len(sig), ed25519.SignatureSize)
	}
	if !ed25519.Verify(pub, payload, sig) {
		t.Error("signature does not verify under the signing key")
	}
	if err := Verify(pub, "test-key", payload, env); err != nil {
		t.Errorf("Verify: %v", err)
	}
}

func TestVerifyRejects(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	otherPub, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate other key: %v", err)
	}
	payload := []byte(`{"version":"1.2.3"}`)
	env, err := Sign(priv, payload, "test-key")
	if err != nil {
		t.Fatalf("Sign: %v", err)
	}

	cases := []struct {
		name    string
		pub     ed25519.PublicKey
		keyID   string
		payload []byte
		env     Envelope
	}{
		{"tampered payload", pub, "test-key", []byte(`{"version":"9.9.9"}`), env},
		{"wrong key", otherPub, "test-key", payload, env},
		{"unknown key_id", pub, "other-key", payload, env},
		{"malformed signature", pub, "test-key", payload, Envelope{KeyID: "test-key", Signature: "!!!"}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			err := Verify(tc.pub, tc.keyID, tc.payload, tc.env)
			if err == nil {
				t.Fatalf("Verify accepted %s", tc.name)
			}
			if strings.Contains(err.Error(), env.Signature) {
				t.Errorf("error leaks the signature: %v", err)
			}
		})
	}
}

func TestParseEnvelopeRejectsMalformed(t *testing.T) {
	validSig := base64.StdEncoding.EncodeToString(make([]byte, ed25519.SignatureSize))
	cases := []struct {
		name string
		raw  string
	}{
		{"not JSON", `{`},
		{"missing key_id", `{"signature":"` + validSig + `"}`},
		{"missing signature", `{"key_id":"k"}`},
		{"invalid base64", `{"key_id":"k","signature":"!!!"}`},
		{"short signature", `{"key_id":"k","signature":"` + base64.StdEncoding.EncodeToString(make([]byte, 32)) + `"}`},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if _, err := ParseEnvelope([]byte(tc.raw)); err == nil {
				t.Fatalf("ParseEnvelope accepted %s", tc.name)
			}
		})
	}
}

func TestParseEnvelopeAcceptsValid(t *testing.T) {
	raw := []byte(`{"key_id":"k","signature":"` + base64.StdEncoding.EncodeToString(make([]byte, ed25519.SignatureSize)) + `"}`)
	env, err := ParseEnvelope(raw)
	if err != nil {
		t.Fatalf("ParseEnvelope: %v", err)
	}
	if env.KeyID != "k" {
		t.Errorf("key_id = %q, want %q", env.KeyID, "k")
	}
}

func TestInstallerURLStaysInDescriptorDirectory(t *testing.T) {
	base := "https://example.test/releases/latest/download/latest.json?token=x#frag"
	want := "https://example.test/releases/latest/download/setup.exe"
	if got := installerURL(base, "setup.exe"); got != want {
		t.Fatalf("installerURL = %q, want %q", got, want)
	}
	for _, bad := range []string{"", ".", "..", "../evil.exe", `dir\evil.exe`, "a/b.exe"} {
		if got := installerURL(base, bad); got != "" {
			t.Errorf("installerURL(%q) = %q, want empty", bad, got)
		}
	}
}

func TestCanonicalUpdatePayloadAndSignArtifact(t *testing.T) {
	if got, want := string(CanonicalUpdatePayload("1.2.3", 4567, "abc")), "1.2.3\n4567\nabc"; got != want {
		t.Fatalf("CanonicalUpdatePayload = %q, want %q", got, want)
	}
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	sig, err := SignArtifact(priv, "test-key", "1.2.3", 4567, "abc")
	if err != nil {
		t.Fatalf("SignArtifact: %v", err)
	}
	if sig.KeyID != "test-key" || sig.Version != "1.2.3" || sig.Size != 4567 || sig.SHA256 != "abc" {
		t.Fatalf("artifact signature = %+v", sig)
	}
	if err := sig.Verify(pub, "test-key"); err != nil {
		t.Fatalf("Verify: %v", err)
	}
	raw, err := sig.SignatureBytes()
	if err != nil || len(raw) != ed25519.SignatureSize {
		t.Fatalf("SignatureBytes = %d, %v", len(raw), err)
	}
}

func TestArtifactSignatureRejects(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	otherPub, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate other key: %v", err)
	}
	base, err := SignArtifact(priv, "test-key", "1.2.3", 4567, "abc")
	if err != nil {
		t.Fatalf("SignArtifact: %v", err)
	}
	cases := []struct {
		name   string
		pub    ed25519.PublicKey
		keyID  string
		mutate func(*ArtifactSignature)
	}{
		{"wrong key", otherPub, "test-key", nil},
		{"wrong key_id", pub, "other-key", nil},
		{"tampered version", pub, "test-key", func(s *ArtifactSignature) { s.Version = "9.9.9" }},
		{"tampered size", pub, "test-key", func(s *ArtifactSignature) { s.Size++ }},
		{"tampered sha256", pub, "test-key", func(s *ArtifactSignature) { s.SHA256 = "def" }},
		{"missing signature", pub, "test-key", func(s *ArtifactSignature) { s.Signature = "" }},
		{"malformed signature", pub, "test-key", func(s *ArtifactSignature) { s.Signature = "!!!" }},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			sig := base
			if tc.mutate != nil {
				tc.mutate(&sig)
			}
			if err := sig.Verify(tc.pub, tc.keyID); err == nil {
				t.Fatalf("Verify accepted %s", tc.name)
			}
		})
	}
}
