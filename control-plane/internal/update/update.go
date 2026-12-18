// Package update defines the signed update descriptor envelope and verifies
// it against the embedded release public key.
package update

import (
	"crypto/ed25519"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"errors"
	"fmt"
)

// ReleaseKeyID identifies the release signing key: "sqlaudit-update-" plus the
// first 8 hex digits of the sha256 of its SPKI encoding.
const ReleaseKeyID = "sqlaudit-update-23ef580e"

// ReleasePublicKeyPEM is the ed25519 release public key (SPKI PEM). It is not
// secret: clients embed it to verify latest.json.sig.
const ReleasePublicKeyPEM = `-----BEGIN PUBLIC KEY-----
MCowBQYDK2VwAyEAcSbJqHf2Wi6utUlgIQjH/TvGpnjKUzpzBVkiqnsnsFg=
-----END PUBLIC KEY-----
`

// ReleasePublicKey parses the embedded release public key.
func ReleasePublicKey() (ed25519.PublicKey, error) {
	return ParsePublicKey([]byte(ReleasePublicKeyPEM))
}

// ParsePublicKey parses an ed25519 SPKI public key from PEM.
func ParsePublicKey(pemBytes []byte) (ed25519.PublicKey, error) {
	block, _ := pem.Decode(pemBytes)
	if block == nil {
		return nil, errors.New("public key: not a PEM document")
	}
	if block.Type != "PUBLIC KEY" {
		return nil, fmt.Errorf("public key: PEM type %q, want %q", block.Type, "PUBLIC KEY")
	}
	parsed, err := x509.ParsePKIXPublicKey(block.Bytes)
	if err != nil {
		return nil, fmt.Errorf("public key: %w", err)
	}
	pub, ok := parsed.(ed25519.PublicKey)
	if !ok {
		return nil, fmt.Errorf("public key: %T is not an ed25519 key", parsed)
	}
	return pub, nil
}

// Envelope is latest.json.sig: the signing key id and the base64 raw ed25519
// signature over the exact latest.json bytes.
type Envelope struct {
	KeyID     string `json:"key_id"`
	Signature string `json:"signature"`
}

// JSON renders the envelope as compact JSON.
func (e Envelope) JSON() ([]byte, error) {
	if err := e.validate(); err != nil {
		return nil, err
	}
	return json.Marshal(e)
}

func (e Envelope) signatureBytes() ([]byte, error) {
	sig, err := base64.StdEncoding.DecodeString(e.Signature)
	if err != nil {
		return nil, fmt.Errorf("update envelope: signature is not valid base64: %w", err)
	}
	if len(sig) != ed25519.SignatureSize {
		return nil, fmt.Errorf("update envelope: signature is %d bytes, want %d", len(sig), ed25519.SignatureSize)
	}
	return sig, nil
}

func (e Envelope) validate() error {
	if e.KeyID == "" {
		return errors.New("update envelope: key_id is empty")
	}
	if e.Signature == "" {
		return errors.New("update envelope: signature is empty")
	}
	_, err := e.signatureBytes()
	return err
}

// ParseEnvelope decodes and validates a latest.json.sig document.
func ParseEnvelope(data []byte) (Envelope, error) {
	var env Envelope
	if err := json.Unmarshal(data, &env); err != nil {
		return Envelope{}, fmt.Errorf("update envelope: %w", err)
	}
	if err := env.validate(); err != nil {
		return Envelope{}, err
	}
	return env, nil
}

// Sign signs payload with priv and returns the envelope carrying keyID.
func Sign(priv ed25519.PrivateKey, payload []byte, keyID string) (Envelope, error) {
	if len(priv) != ed25519.PrivateKeySize {
		return Envelope{}, fmt.Errorf("update sign: private key is %d bytes, want %d", len(priv), ed25519.PrivateKeySize)
	}
	if keyID == "" {
		return Envelope{}, errors.New("update sign: key_id is empty")
	}
	sig := ed25519.Sign(priv, payload)
	return Envelope{KeyID: keyID, Signature: base64.StdEncoding.EncodeToString(sig)}, nil
}

// Verify checks that env carries expectedKeyID and a valid ed25519 signature
// over payload under pub.
func Verify(pub ed25519.PublicKey, expectedKeyID string, payload []byte, env Envelope) error {
	if len(pub) != ed25519.PublicKeySize {
		return fmt.Errorf("update verify: public key is %d bytes, want %d", len(pub), ed25519.PublicKeySize)
	}
	if env.KeyID != expectedKeyID {
		return fmt.Errorf("update verify: unknown key_id %q, want %q", env.KeyID, expectedKeyID)
	}
	sig, err := env.signatureBytes()
	if err != nil {
		return err
	}
	if !ed25519.Verify(pub, payload, sig) {
		return errors.New("update verify: signature does not match payload")
	}
	return nil
}
