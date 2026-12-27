package api

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"errors"
	"net/http"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	bearerPrefix = "Bearer "

	methodLDAP       = "ldap"
	methodAdminToken = "admin_token"
	methodAPIToken   = "api_token"

	// sessionTouchEvery bounds last_seen_at writes to one per session per interval.
	sessionTouchEvery = time.Minute
)

// SessionStore is the session persistence the API needs.
type SessionStore interface {
	CreateSession(ctx context.Context, sess store.Session) error
	SessionByHash(ctx context.Context, tokenHash string) (store.Session, error)
	ListSessions(ctx context.Context) ([]store.Session, error)
	TouchSession(ctx context.Context, tokenHash string, now time.Time) error
	DeleteSession(ctx context.Context, tokenHash string) error
	DeleteSessionByID(ctx context.Context, id string) (bool, error)
	PurgeExpiredSessions(ctx context.Context, now time.Time) (int64, error)
}

// access is the authorization policy of one registered route. Every route
// declares one when it is registered (see routes), so a new route cannot skip
// the policy.
type access struct {
	// public routes need no token (login).
	public bool
	// viewer reports whether the read-only viewer role may make this request;
	// the admin role may always. Nil means admin only.
	viewer func(*http.Request) bool
}

var (
	accessPublic   = access{public: true}
	accessAdmin    = access{}
	accessReadOnly = access{viewer: func(r *http.Request) bool { return r.Method == http.MethodGet }}
	// accessAnyRole is for endpoints every authenticated role may call
	// (own identity, own logout) and for the 404 catch-alls.
	accessAnyRole = access{viewer: func(*http.Request) bool { return true }}
	// accessAgentSub lets a viewer read the order state of an agent only.
	accessAgentSub = access{viewer: func(r *http.Request) bool {
		return r.Method == http.MethodGet && strings.HasSuffix(r.URL.Path, "/orders")
	}}
	// accessInstances: viewers may read instance metadata and the script
	// catalogue, never installers, bundles or generated scripts.
	accessInstances = access{viewer: func(r *http.Request) bool {
		if r.Method != http.MethodGet {
			return false
		}
		_, sub, hasSub := strings.Cut(strings.TrimPrefix(r.URL.Path, "/api/instances/"), "/")
		return !hasSub || sub == "scripts"
	}}
)

// principal is the authenticated caller of a request.
type principal struct {
	user      auth.User
	method    string
	expiresAt time.Time // zero for the admin token
	tokenHash string    // session hash; empty for the admin token
}

type principalKey struct{}

func principalFrom(r *http.Request) (principal, bool) {
	p, ok := r.Context().Value(principalKey{}).(principal)
	return p, ok
}

func isAPIPath(p string) bool { return p == "/api" || strings.HasPrefix(p, "/api/") }

// authenticate guards every /api route: the admin bearer token (break-glass,
// role admin) or a directory session token, then the route's access policy.
// The static UI stays public so it can render its login. With an empty admin
// token only sessions can authenticate (fail closed otherwise).
func (s *server) authenticate(adminToken string, mux *http.ServeMux, policies map[string]access) http.Handler {
	want := sha256.Sum256([]byte(adminToken))
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !isAPIPath(r.URL.Path) {
			mux.ServeHTTP(w, r)
			return
		}
		// Unknown patterns (including mux redirects) fail closed to admin only.
		_, pattern := mux.Handler(r)
		acc := policies[pattern]
		if acc.public {
			mux.ServeHTTP(w, r)
			return
		}
		p, status := s.resolvePrincipal(r, adminToken != "", want)
		switch status {
		case http.StatusOK:
		case http.StatusInternalServerError:
			writeError(w, status, "internal server error")
			return
		default:
			w.Header().Set("WWW-Authenticate", "Bearer")
			writeError(w, http.StatusUnauthorized, "unauthorized")
			return
		}
		if p.user.Role != auth.RoleAdmin && (acc.viewer == nil || !acc.viewer(r)) {
			writeError(w, http.StatusForbidden, "forbidden")
			return
		}
		r = r.WithContext(context.WithValue(r.Context(), principalKey{}, p))
		if p.user.Role == auth.RoleAdmin && isAdminAuditMethod(r.Method) && isAPIPath(r.URL.Path) {
			sw := &auditStatusRecorder{ResponseWriter: w, status: http.StatusOK}
			mux.ServeHTTP(sw, r)
			s.recordAdminAudit(r, sw.status)
			return
		}
		mux.ServeHTTP(w, r)
	})
}

// resolvePrincipal maps the Authorization header to a principal; the status is
// 200, 401 or 500.
func (s *server) resolvePrincipal(r *http.Request, adminConfigured bool, want [sha256.Size]byte) (principal, int) {
	token, ok := bearerToken(r.Header.Get("Authorization"))
	if !ok {
		return principal{}, http.StatusUnauthorized
	}
	got := sha256.Sum256([]byte(token))
	if adminConfigured && subtle.ConstantTimeCompare(got[:], want[:]) == 1 {
		return principal{
			user:   auth.User{Username: "admin", DisplayName: "Administrator", Role: auth.RoleAdmin},
			method: methodAdminToken,
		}, http.StatusOK
	}
	hash := auth.HashToken(token)
	tok, tokErr := s.store.APITokenByHash(r.Context(), hash)
	switch {
	case tokErr == nil:
		tokenNow := s.now()
		if tok.RevokedAt != nil || (tok.ExpiresAt != nil && !tokenNow.Before(*tok.ExpiresAt)) {
			return principal{}, http.StatusUnauthorized
		}
		var role string
		switch tok.Scope {
		case store.APITokenScopeRead:
			role = auth.RoleViewer
		case store.APITokenScopeAdmin:
			role = auth.RoleAdmin
		default:
			return principal{}, http.StatusUnauthorized
		}
		if tok.LastUsedAt == nil || tokenNow.Sub(*tok.LastUsedAt) >= sessionTouchEvery {
			if err := s.store.TouchAPIToken(r.Context(), tok.ID, tokenNow); err != nil {
				s.log.Warn("touch api token failed", "error", err)
			}
		}
		var expires time.Time
		if tok.ExpiresAt != nil {
			expires = *tok.ExpiresAt
		}
		return principal{
			user:   auth.User{Username: tok.Name, DisplayName: tok.Name, Role: role},
			method: methodAPIToken, expiresAt: expires,
		}, http.StatusOK
	case !errors.Is(tokErr, store.ErrAPITokenNotFound):
		s.log.Error("load api token failed", "error", tokErr)
		return principal{}, http.StatusInternalServerError
	}
	sess, err := s.store.SessionByHash(r.Context(), hash)
	if errors.Is(err, store.ErrSessionNotFound) {
		return principal{}, http.StatusUnauthorized
	}
	if err != nil {
		s.log.Error("load session failed", "error", err)
		return principal{}, http.StatusInternalServerError
	}
	now := s.now()
	effectiveExpiry := sess.ExpiresAt
	if hard := sess.CreatedAt.Add(maxSessionLifetime); effectiveExpiry.After(hard) {
		effectiveExpiry = hard
	}
	if !now.Before(effectiveExpiry) {
		if err := s.store.DeleteSession(r.Context(), hash); err != nil {
			s.log.Warn("delete expired session failed", "error", err)
		}
		return principal{}, http.StatusUnauthorized
	}
	if sess.Role != auth.RoleAdmin && sess.Role != auth.RoleViewer {
		return principal{}, http.StatusUnauthorized
	}
	if now.Sub(sess.LastSeenAt) >= sessionTouchEvery {
		if err := s.store.TouchSession(r.Context(), hash, now); err != nil {
			s.log.Warn("touch session failed", "error", err)
		}
	}
	return principal{
		user:   auth.User{Username: sess.Username, DisplayName: sess.DisplayName, Role: sess.Role},
		method: methodLDAP, expiresAt: effectiveExpiry, tokenHash: hash,
	}, http.StatusOK
}

func bearerToken(header string) (string, bool) {
	if len(header) <= len(bearerPrefix) || !strings.EqualFold(header[:len(bearerPrefix)], bearerPrefix) {
		return "", false
	}
	return header[len(bearerPrefix):], true
}

func (s *server) handleSession(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	writeJSON(w, http.StatusOK, map[string]bool{"ok": true})
}
