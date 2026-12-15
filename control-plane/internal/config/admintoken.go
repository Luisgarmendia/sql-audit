package config

import (
	"crypto/rand"
	"encoding/base64"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
)

const (
	adminTokenEnv = "CONTROLD_ADMIN_TOKEN"
	// AdminTokenMinLen is the minimum accepted admin token length in characters.
	AdminTokenMinLen = 32
	adminTokenBytes  = 32
)

// AdminToken returns the bearer token that protects the HTTP API.
//
// Source order: CONTROLD_ADMIN_TOKEN (at least 32 characters); else the token
// file at path; else a new random token (32 bytes, base64url without padding)
// is written to path with mode 0600 (create-exclusive) and the path is logged.
// The token itself is never logged.
func AdminToken(path string, getenv func(string) string, log *slog.Logger) (string, error) {
	if v := strings.TrimSpace(getenv(adminTokenEnv)); v != "" {
		if err := checkAdminToken(v); err != nil {
			return "", fmt.Errorf("%s: %w", adminTokenEnv, err)
		}
		return v, nil
	}
	data, err := os.ReadFile(path)
	if err == nil {
		v := strings.TrimSpace(string(data))
		if err := checkAdminToken(v); err != nil {
			return "", fmt.Errorf("admin token file %s: %w", path, err)
		}
		return v, nil
	}
	if !errors.Is(err, os.ErrNotExist) {
		return "", fmt.Errorf("read admin token file: %w", err)
	}

	raw := make([]byte, adminTokenBytes)
	if _, err := rand.Read(raw); err != nil {
		return "", fmt.Errorf("generate admin token: %w", err)
	}
	tok := base64.RawURLEncoding.EncodeToString(raw)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return "", fmt.Errorf("create admin token dir: %w", err)
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return "", fmt.Errorf("create admin token file: %w", err)
	}
	_, werr := f.WriteString(tok + "\n")
	if cerr := f.Close(); werr == nil {
		werr = cerr
	}
	if werr != nil {
		_ = os.Remove(path) // never leave a truncated token behind
		return "", fmt.Errorf("write admin token file: %w", werr)
	}
	log.Info("admin token written to " + path)
	return tok, nil
}

// checkAdminToken never includes the value in its error.
func checkAdminToken(v string) error {
	if len(v) < AdminTokenMinLen {
		return fmt.Errorf("admin token must be at least %d characters", AdminTokenMinLen)
	}
	return nil
}
