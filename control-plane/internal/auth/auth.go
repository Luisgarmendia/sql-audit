// Package auth implements directory (AD/LDAP) authentication, session tokens
// and login throttling for the control-plane API.
package auth

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"strings"
)

// Roles a session can carry.
const (
	RoleAdmin  = "admin"
	RoleViewer = "viewer"
)

// DefaultUserFilter is the Active Directory user search filter.
const DefaultUserFilter = "(&(objectClass=user)(sAMAccountName={username}))"

// Sentinel errors a Directory returns; anything else is an infrastructure
// failure (directory unreachable, bad service credentials, ...).
var (
	// ErrInvalidCredentials covers unknown user and wrong password alike so
	// callers cannot tell them apart.
	ErrInvalidCredentials = errors.New("invalid username or password")
	// ErrNotInGroup means the credentials are valid but the user belongs to
	// neither the admin nor the viewer group.
	ErrNotInGroup = errors.New("user is not in an allowed group")
)

// ErrAmbiguousUser means the user filter matched more than one entry, which
// points at a misconfigured user_filter. It also satisfies
// errors.Is(err, ErrInvalidCredentials) so callers that do not care treat it
// like an unknown user.
var ErrAmbiguousUser = errors.New("user filter matched more than one entry")

// AmbiguousUserError carries the match count when known (0 when only a
// size-limit overflow was seen).
type AmbiguousUserError struct{ Matches int }

func (e *AmbiguousUserError) Error() string { return ErrAmbiguousUser.Error() }

// Is makes the error match ErrAmbiguousUser and ErrInvalidCredentials.
func (e *AmbiguousUserError) Is(target error) bool {
	return target == ErrAmbiguousUser || target == ErrInvalidCredentials
}

// Config is the directory connection and role-mapping configuration.
type Config struct {
	URL                string
	StartTLS           bool
	InsecureSkipVerify bool
	CAPEM              string
	BindDN             string
	BindPassword       string
	BaseDN             string
	UserFilter         string
	AdminGroupDN       string
	ViewerGroupDN      string
}

// User is an authenticated directory user with the role mapped from groups.
type User struct {
	Username    string `json:"username"`
	DisplayName string `json:"display_name"`
	Role        string `json:"role"`
}

// Directory authenticates a user against the configured directory. username is
// passed as typed by the user; implementations normalize it with
// NormalizeUsername. It returns ErrInvalidCredentials or ErrNotInGroup for the
// corresponding outcomes.
type Directory interface {
	Authenticate(ctx context.Context, cfg Config, username, password string) (User, error)
}

// NormalizeUsername strips a leading "DOMAIN\" and a trailing "@realm" and
// trims spaces, leaving the bare account name.
func NormalizeUsername(username string) string {
	u := strings.TrimSpace(username)
	if i := strings.LastIndex(u, `\`); i >= 0 {
		u = u[i+1:]
	}
	if i := strings.Index(u, "@"); i >= 0 {
		u = u[:i]
	}
	return strings.TrimSpace(u)
}

// NewToken returns a fresh opaque session token: 32 random bytes,
// base64url-encoded.
func NewToken() (string, error) {
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", fmt.Errorf("generate session token: %w", err)
	}
	return base64.RawURLEncoding.EncodeToString(b), nil
}

// HashToken returns the hex SHA-256 of a token; only this is persisted.
func HashToken(token string) string {
	sum := sha256.Sum256([]byte(token))
	return hex.EncodeToString(sum[:])
}

// APITokenPrefix marks scoped API token secrets.
const APITokenPrefix = "sqlaudit_pat_"

// NewAPIToken returns a fresh scoped API token secret: APITokenPrefix plus 32
// random bytes base64url-encoded without padding.
func NewAPIToken() (string, error) {
	raw, err := NewToken()
	if err != nil {
		return "", err
	}
	return APITokenPrefix + raw, nil
}

// NewTokenID returns a random 16 lowercase hex character API token id.
func NewTokenID() (string, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", fmt.Errorf("generate token id: %w", err)
	}
	return hex.EncodeToString(b), nil
}
