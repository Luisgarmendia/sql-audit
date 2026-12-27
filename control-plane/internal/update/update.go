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
	"strconv"
	"strings"
	"time"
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

// CanonicalUpdatePayload is the exact payload signed for an updated artifact:
// version + "\n" + size + "\n" + sha256.
func CanonicalUpdatePayload(version string, size uint64, sha256 string) []byte {
	return []byte(version + "\n" + strconv.FormatUint(size, 10) + "\n" + sha256)
}

// NextKey is the optional next release signing key carried inside the signed
// latest.json manifest. PublicKey is the standard base64 encoding of the raw
// 32-byte Ed25519 public key.
type NextKey struct {
	KeyID     string `json:"key_id"`
	PublicKey string `json:"public_key"`
}

// ArtifactSignature is the signed descriptor of one release artifact (the
// platform installer or an agent binary). Signature is base64 raw Ed25519.
// Expires and NextKey are copied from the signed latest.json manifest when the
// descriptor is served to clients.
type ArtifactSignature struct {
	Version   string   `json:"version"`
	Size      uint64   `json:"size"`
	SHA256    string   `json:"sha256"`
	KeyID     string   `json:"key_id"`
	Signature string   `json:"signature"`
	Expires   string   `json:"expires,omitempty"`
	NextKey   *NextKey `json:"next_key,omitempty"`
}

// SignArtifact signs the canonical payload of an artifact with priv.
func SignArtifact(priv ed25519.PrivateKey, keyID, version string, size uint64, sha256 string) (ArtifactSignature, error) {
	if len(priv) != ed25519.PrivateKeySize {
		return ArtifactSignature{}, fmt.Errorf("update sign: private key is %d bytes, want %d", len(priv), ed25519.PrivateKeySize)
	}
	if keyID == "" {
		return ArtifactSignature{}, errors.New("update sign: key_id is empty")
	}
	version = strings.TrimSpace(version)
	if version == "" {
		return ArtifactSignature{}, errors.New("update sign: version is empty")
	}
	sha256 = strings.ToLower(strings.TrimSpace(sha256))
	if sha256 == "" {
		return ArtifactSignature{}, errors.New("update sign: sha256 is empty")
	}
	sig := ed25519.Sign(priv, CanonicalUpdatePayload(version, size, sha256))
	return ArtifactSignature{
		Version:   version,
		Size:      size,
		SHA256:    sha256,
		KeyID:     keyID,
		Signature: base64.StdEncoding.EncodeToString(sig),
	}, nil
}

// SignatureBytes decodes the raw Ed25519 signature of a signed artifact.
func (s ArtifactSignature) SignatureBytes() ([]byte, error) {
	if strings.TrimSpace(s.Signature) == "" {
		return nil, errors.New("update signature: signature is empty")
	}
	sig, err := base64.StdEncoding.DecodeString(s.Signature)
	if err != nil {
		return nil, fmt.Errorf("update signature: signature is not valid base64: %w", err)
	}
	if len(sig) != ed25519.SignatureSize {
		return nil, fmt.Errorf("update signature: signature is %d bytes, want %d", len(sig), ed25519.SignatureSize)
	}
	return sig, nil
}

// Verify checks key_id and the Ed25519 signature over version, size and
// sha256 under pub.
func (s ArtifactSignature) Verify(pub ed25519.PublicKey, expectedKeyID string) error {
	if len(pub) != ed25519.PublicKeySize {
		return fmt.Errorf("update signature: public key is %d bytes, want %d", len(pub), ed25519.PublicKeySize)
	}
	if s.KeyID != expectedKeyID {
		return fmt.Errorf("update signature: unknown key_id %q, want %q", s.KeyID, expectedKeyID)
	}
	sig, err := s.SignatureBytes()
	if err != nil {
		return err
	}
	payload := CanonicalUpdatePayload(s.Version, s.Size, strings.ToLower(strings.TrimSpace(s.SHA256)))
	if !ed25519.Verify(pub, payload, sig) {
		return errors.New("update signature: signature does not match payload")
	}
	return nil
}

// DecodePublicKey decodes the base64 raw 32-byte Ed25519 public key of a
// NextKey.
func (n NextKey) DecodePublicKey() (ed25519.PublicKey, error) {
	raw, err := base64.StdEncoding.DecodeString(strings.TrimSpace(n.PublicKey))
	if err != nil {
		return nil, fmt.Errorf("next_key: public_key is not valid base64: %w", err)
	}
	if len(raw) != ed25519.PublicKeySize {
		return nil, fmt.Errorf("next_key: public_key is %d bytes, want %d", len(raw), ed25519.PublicKeySize)
	}
	return ed25519.PublicKey(raw), nil
}

// Validate checks the key id and public key of a signed next_key.
func (n NextKey) Validate() error {
	if strings.TrimSpace(n.KeyID) == "" {
		return errors.New("next_key: key_id is empty")
	}
	_, err := n.DecodePublicKey()
	return err
}

// Normalize trims the key id and re-encodes the base64 public key.
func (n NextKey) Normalize() (NextKey, error) {
	if err := n.Validate(); err != nil {
		return NextKey{}, err
	}
	pub, err := n.DecodePublicKey()
	if err != nil {
		return NextKey{}, err
	}
	return NextKey{
		KeyID:     strings.TrimSpace(n.KeyID),
		PublicKey: base64.StdEncoding.EncodeToString(pub),
	}, nil
}

// ValidateExpiry refuses a manifest whose signed expires timestamp is in the
// past. An absent expires (pre-freshness releases) is accepted.
func ValidateExpiry(expires string, now time.Time) error {
	trimmed := strings.TrimSpace(expires)
	if trimmed == "" {
		return nil
	}
	expiry, err := time.Parse(time.RFC3339, trimmed)
	if err != nil {
		return fmt.Errorf("latest.json: expires %q is not RFC3339: %w", trimmed, err)
	}
	if !now.UTC().Before(expiry.UTC()) {
		return fmt.Errorf("latest.json: descriptor expired at %s", expiry.UTC().Format(time.RFC3339))
	}
	return nil
}
