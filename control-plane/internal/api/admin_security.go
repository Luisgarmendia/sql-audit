package api

import (
	"context"
	"errors"
	"net/http"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	defaultAdminAuditLimit = 100
	maxAdminAuditLimit     = 500
)

// APITokenStore is the scoped API token persistence the API needs.
type APITokenStore interface {
	CreateAPIToken(ctx context.Context, t store.APIToken) error
	APITokenByHash(ctx context.Context, tokenHash string) (store.APIToken, error)
	ListAPITokens(ctx context.Context) ([]store.APIToken, error)
	RotateAPIToken(ctx context.Context, id, newTokenHash string) (store.APIToken, error)
	RevokeAPIToken(ctx context.Context, id string, now time.Time) (store.APIToken, error)
	TouchAPIToken(ctx context.Context, id string, now time.Time) error
}

// AdminAuditStore is the admin action audit trail persistence the API needs.
type AdminAuditStore interface {
	InsertAdminAudit(ctx context.Context, e store.AdminAuditEntry) error
	ListAdminAudit(ctx context.Context, beforeID int64, limit int) ([]store.AdminAuditEntry, bool, error)
}

type apiTokenResponse struct {
	ID         string  `json:"id"`
	Name       string  `json:"name"`
	Scope      string  `json:"scope"`
	CreatedAt  string  `json:"created_at"`
	ExpiresAt  *string `json:"expires_at"`
	RevokedAt  *string `json:"revoked_at"`
	LastUsedAt *string `json:"last_used_at"`
}

func formatTimeValuePtr(t *time.Time) *string {
	if t == nil {
		return nil
	}
	return formatTimePtr(*t)
}

func toAPITokenResponse(t store.APIToken) apiTokenResponse {
	return apiTokenResponse{
		ID: t.ID, Name: t.Name, Scope: t.Scope, CreatedAt: formatTime(t.CreatedAt),
		ExpiresAt: formatTimeValuePtr(t.ExpiresAt), RevokedAt: formatTimeValuePtr(t.RevokedAt),
		LastUsedAt: formatTimeValuePtr(t.LastUsedAt),
	}
}

type apiTokenListResponse struct {
	Tokens []apiTokenResponse `json:"tokens"`
}

type apiTokenEnvelope struct {
	Token apiTokenResponse `json:"token"`
}

type apiTokenSecretResponse struct {
	Token  apiTokenResponse `json:"token"`
	Secret string           `json:"secret"`
}

type apiTokenCreateRequest struct {
	Name      string  `json:"name"`
	Scope     string  `json:"scope"`
	ExpiresAt *string `json:"expires_at"`
}

func (s *server) handleAPITokens(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		tokens, err := s.store.ListAPITokens(r.Context())
		if err != nil {
			s.internalError(w, "list api tokens failed", err)
			return
		}
		out := make([]apiTokenResponse, 0, len(tokens))
		for _, t := range tokens {
			out = append(out, toAPITokenResponse(t))
		}
		writeJSON(w, http.StatusOK, apiTokenListResponse{Tokens: out})
	case http.MethodPost:
		s.createAPIToken(w, r)
	default:
		methodNotAllowed(w, "GET, POST")
	}
}

func (s *server) createAPIToken(w http.ResponseWriter, r *http.Request) {
	var req apiTokenCreateRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	name := strings.TrimSpace(req.Name)
	if name == "" {
		writeError(w, http.StatusBadRequest, "name is required")
		return
	}
	if utf8.RuneCountInString(name) > 100 {
		writeError(w, http.StatusBadRequest, "name must be at most 100 characters")
		return
	}
	if req.Scope != store.APITokenScopeRead && req.Scope != store.APITokenScopeAdmin {
		writeError(w, http.StatusBadRequest, "scope must be read or admin")
		return
	}
	now := s.now().UTC()
	var expiresAt *time.Time
	if req.ExpiresAt != nil {
		parsed, err := time.Parse(time.RFC3339, strings.TrimSpace(*req.ExpiresAt))
		if err != nil || !parsed.After(now) {
			writeError(w, http.StatusBadRequest, "expires_at must be a future RFC3339 timestamp")
			return
		}
		utc := parsed.UTC()
		expiresAt = &utc
	}
	id, err := auth.NewTokenID()
	if err != nil {
		s.internalError(w, "generate api token id failed", err)
		return
	}
	secret, err := auth.NewAPIToken()
	if err != nil {
		s.internalError(w, "generate api token secret failed", err)
		return
	}
	tok := store.APIToken{
		ID: id, Name: name, Scope: req.Scope, TokenHash: auth.HashToken(secret),
		CreatedBy: actorName(r), CreatedAt: now, ExpiresAt: expiresAt,
	}
	if err := s.store.CreateAPIToken(r.Context(), tok); err != nil {
		s.internalError(w, "create api token failed", err)
		return
	}
	s.publishSecurity("token", "created")
	noStore(w)
	writeJSON(w, http.StatusCreated, apiTokenSecretResponse{Token: toAPITokenResponse(tok), Secret: secret})
}

func (s *server) handleAPITokenSub(w http.ResponseWriter, r *http.Request) {
	rest := strings.TrimPrefix(r.URL.Path, "/api/auth/tokens/")
	if id, ok := strings.CutSuffix(rest, "/rotate"); ok {
		if id == "" || strings.Contains(id, "/") {
			writeError(w, http.StatusNotFound, "token not found")
			return
		}
		if r.Method != http.MethodPost {
			methodNotAllowed(w, http.MethodPost)
			return
		}
		s.rotateAPIToken(w, r, id)
		return
	}
	if rest == "" || strings.Contains(rest, "/") {
		writeError(w, http.StatusNotFound, "token not found")
		return
	}
	if r.Method != http.MethodDelete {
		methodNotAllowed(w, http.MethodDelete)
		return
	}
	s.revokeAPIToken(w, r, rest)
}

func (s *server) rotateAPIToken(w http.ResponseWriter, r *http.Request, id string) {
	secret, err := auth.NewAPIToken()
	if err != nil {
		s.internalError(w, "generate api token secret failed", err)
		return
	}
	tok, err := s.store.RotateAPIToken(r.Context(), id, auth.HashToken(secret))
	switch {
	case errors.Is(err, store.ErrAPITokenNotFound):
		writeError(w, http.StatusNotFound, "token not found")
		return
	case errors.Is(err, store.ErrAPITokenRevoked):
		writeError(w, http.StatusConflict, "token is revoked")
		return
	case err != nil:
		s.internalError(w, "rotate api token failed", err)
		return
	}
	s.publishSecurity("token", "updated")
	noStore(w)
	writeJSON(w, http.StatusOK, apiTokenSecretResponse{Token: toAPITokenResponse(tok), Secret: secret})
}

func (s *server) revokeAPIToken(w http.ResponseWriter, r *http.Request, id string) {
	tok, err := s.store.RevokeAPIToken(r.Context(), id, s.now().UTC())
	if errors.Is(err, store.ErrAPITokenNotFound) {
		writeError(w, http.StatusNotFound, "token not found")
		return
	}
	if err != nil {
		s.internalError(w, "revoke api token failed", err)
		return
	}
	s.publishSecurity("token", "revoked")
	writeJSON(w, http.StatusOK, apiTokenEnvelope{Token: toAPITokenResponse(tok)})
}

type sessionResponse struct {
	ID          string `json:"id"`
	Username    string `json:"username"`
	DisplayName string `json:"display_name"`
	Role        string `json:"role"`
	CreatedAt   string `json:"created_at"`
	ExpiresAt   string `json:"expires_at"`
	LastSeenAt  string `json:"last_seen_at"`
	Current     bool   `json:"current"`
}

type sessionsResponse struct {
	Sessions []sessionResponse `json:"sessions"`
}

func (s *server) handleSessions(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	sessions, err := s.store.ListSessions(r.Context())
	if err != nil {
		s.internalError(w, "list sessions failed", err)
		return
	}
	p, _ := principalFrom(r)
	out := make([]sessionResponse, 0, len(sessions))
	for _, sess := range sessions {
		out = append(out, sessionResponse{
			ID: store.SessionID(sess.TokenHash), Username: sess.Username, DisplayName: sess.DisplayName, Role: sess.Role,
			CreatedAt: formatTime(sess.CreatedAt), ExpiresAt: formatTime(sess.ExpiresAt), LastSeenAt: formatTime(sess.LastSeenAt),
			Current: p.method == methodLDAP && p.tokenHash != "" && p.tokenHash == sess.TokenHash,
		})
	}
	writeJSON(w, http.StatusOK, sessionsResponse{Sessions: out})
}

func isSessionID(id string) bool {
	if len(id) != 16 {
		return false
	}
	for i := 0; i < len(id); i++ {
		c := id[i]
		if (c < '0' || c > '9') && (c < 'a' || c > 'f') {
			return false
		}
	}
	return true
}

func (s *server) handleSessionSub(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodDelete {
		methodNotAllowed(w, http.MethodDelete)
		return
	}
	id := strings.TrimPrefix(r.URL.Path, "/api/auth/sessions/")
	if !isSessionID(id) {
		writeError(w, http.StatusNotFound, "session not found")
		return
	}
	deleted, err := s.store.DeleteSessionByID(r.Context(), id)
	if err != nil {
		s.internalError(w, "delete session failed", err)
		return
	}
	if !deleted {
		writeError(w, http.StatusNotFound, "session not found")
		return
	}
	s.publishSecurity("session", "revoked")
	writeJSON(w, http.StatusOK, map[string]bool{"revoked": true})
}

type adminAuditEntryResponse struct {
	ID     int64  `json:"id"`
	At     string `json:"at"`
	Actor  string `json:"actor"`
	Method string `json:"method"`
	Path   string `json:"path"`
	Status int    `json:"status"`
}

type adminAuditListResponse struct {
	Entries []adminAuditEntryResponse `json:"entries"`
	HasMore bool                      `json:"has_more"`
}

func (s *server) handleAdminAudit(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	limit := defaultAdminAuditLimit
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 1 || n > maxAdminAuditLimit {
			writeError(w, http.StatusBadRequest, "limit must be an integer between 1 and 500")
			return
		}
		limit = n
	}
	var beforeID int64
	if v := q.Get("before_id"); v != "" {
		n, err := strconv.ParseInt(v, 10, 64)
		if err != nil || n <= 0 {
			writeError(w, http.StatusBadRequest, "before_id must be a positive integer")
			return
		}
		beforeID = n
	}
	entries, hasMore, err := s.store.ListAdminAudit(r.Context(), beforeID, limit)
	if err != nil {
		s.internalError(w, "list admin audit failed", err)
		return
	}
	out := make([]adminAuditEntryResponse, 0, len(entries))
	for _, e := range entries {
		out = append(out, adminAuditEntryResponse{
			ID: e.ID, At: formatTime(e.At), Actor: e.Actor, Method: e.Method, Path: e.Path, Status: e.Status,
		})
	}
	writeJSON(w, http.StatusOK, adminAuditListResponse{Entries: out, HasMore: hasMore})
}

func isAdminAuditMethod(method string) bool {
	switch method {
	case http.MethodPost, http.MethodPut, http.MethodPatch, http.MethodDelete:
		return true
	}
	return false
}

type auditStatusRecorder struct {
	http.ResponseWriter
	status int
	wrote  bool
}

func (w *auditStatusRecorder) WriteHeader(code int) {
	if !w.wrote {
		w.status = code
		w.wrote = true
	}
	w.ResponseWriter.WriteHeader(code)
}

func (w *auditStatusRecorder) Write(p []byte) (int, error) {
	if !w.wrote {
		w.WriteHeader(http.StatusOK)
	}
	return w.ResponseWriter.Write(p)
}

func (w *auditStatusRecorder) Unwrap() http.ResponseWriter { return w.ResponseWriter }

func (s *server) recordAdminAudit(r *http.Request, status int) {
	entry := store.AdminAuditEntry{
		At: s.now().UTC(), Actor: actorName(r), Method: r.Method, Path: r.URL.Path, Status: status,
	}
	if err := s.store.InsertAdminAudit(r.Context(), entry); err != nil {
		s.log.Warn("record admin audit failed", "error", err)
	}
}
