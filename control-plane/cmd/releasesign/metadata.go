package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/update"
)

// manifestMetadata computes the signed expires timestamp (default 30 days
// ahead) and optional signed next_key from the command flags.
func manifestMetadata(expiresFlag, nextKeyID, nextPublicKey string, now time.Time) (string, *update.NextKey, error) {
	expires := strings.TrimSpace(expiresFlag)
	if expires == "" {
		expires = now.UTC().Add(30 * 24 * time.Hour).Format(time.RFC3339)
	} else {
		parsed, err := time.Parse(time.RFC3339, expires)
		if err != nil {
			return "", nil, fmt.Errorf("expires %q is not RFC3339: %w", expires, err)
		}
		expires = parsed.UTC().Format(time.RFC3339)
	}
	id := strings.TrimSpace(nextKeyID)
	pub := strings.TrimSpace(nextPublicKey)
	if (id == "") != (pub == "") {
		return "", nil, errors.New("-next-key-id and -next-public-key must be given together")
	}
	if id == "" {
		return expires, nil, nil
	}
	next := update.NextKey{KeyID: id, PublicKey: pub}
	normalized, err := next.Normalize()
	if err != nil {
		return "", nil, err
	}
	return expires, &normalized, nil
}

func applyManifestMetadata(doc map[string]json.RawMessage, expires string, next *update.NextKey) error {
	encodedExpires, err := json.Marshal(expires)
	if err != nil {
		return fmt.Errorf("encode expires: %w", err)
	}
	doc["expires"] = encodedExpires
	if next != nil {
		encodedNext, err := json.Marshal(next)
		if err != nil {
			return fmt.Errorf("encode next_key: %w", err)
		}
		doc["next_key"] = encodedNext
	}
	return nil
}

func encodeLatestDoc(doc map[string]json.RawMessage, expires string, next *update.NextKey) ([]byte, error) {
	if err := applyManifestMetadata(doc, expires, next); err != nil {
		return nil, err
	}
	out, err := json.Marshal(doc)
	if err != nil {
		return nil, fmt.Errorf("encode latest.json: %w", err)
	}
	return out, nil
}

// decodeLatestDoc parses latest.json while keeping every other member.
func decodeLatestDoc(raw []byte) (map[string]json.RawMessage, error) {
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		return nil, fmt.Errorf("parse latest.json: %w", err)
	}
	if doc == nil {
		return nil, errors.New("parse latest.json: document is not an object")
	}
	return doc, nil
}

// signLatest embeds expires and optional next_key into latest.json, signs the
// exact rewritten bytes and writes both files only after the key is valid.
func signLatest(latestPath, sigPath, keyEnv, keyID, expiresFlag, nextKeyID, nextPublicKey string, now time.Time) error {
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		return fmt.Errorf("read latest descriptor: %w", err)
	}
	doc, err := decodeLatestDoc(raw)
	if err != nil {
		return err
	}
	expires, next, err := manifestMetadata(expiresFlag, nextKeyID, nextPublicKey, now)
	if err != nil {
		return err
	}
	out, err := encodeLatestDoc(doc, expires, next)
	if err != nil {
		return err
	}
	priv, err := signingKey(keyEnv)
	if err != nil {
		return err
	}
	env, err := update.Sign(priv, out, keyID)
	if err != nil {
		return err
	}
	rawEnv, err := env.JSON()
	if err != nil {
		return err
	}
	if err := os.WriteFile(latestPath, out, 0o644); err != nil {
		return fmt.Errorf("write latest descriptor: %w", err)
	}
	if err := os.WriteFile(sigPath, rawEnv, 0o644); err != nil {
		return fmt.Errorf("write signature envelope: %w", err)
	}
	return nil
}

// validatePayloadExpiry refuses a verified payload whose signed expires is in
// the past.
func validatePayloadExpiry(payload []byte, now time.Time) error {
	var doc struct {
		Expires string `json:"expires"`
	}
	if err := json.Unmarshal(payload, &doc); err != nil {
		return nil
	}
	return update.ValidateExpiry(doc.Expires, now)
}
