package api

import (
	"crypto/sha256"
	"crypto/subtle"
	"net/http"
	"strings"
)

const bearerPrefix = "Bearer "

// requireAdminToken guards every /api route with the admin bearer token; the
// static UI stays public so it can render its login. An empty token rejects
// every API request (fail closed).
func requireAdminToken(token string, next http.Handler) http.Handler {
	want := sha256.Sum256([]byte(token))
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api" || strings.HasPrefix(r.URL.Path, "/api/") {
			if token == "" || !validBearer(r.Header.Get("Authorization"), want) {
				w.Header().Set("WWW-Authenticate", "Bearer")
				writeError(w, http.StatusUnauthorized, "unauthorized")
				return
			}
		}
		next.ServeHTTP(w, r)
	})
}

// validBearer compares SHA-256 digests in constant time so the comparison
// leaks neither content nor length of the token.
func validBearer(header string, want [sha256.Size]byte) bool {
	if len(header) <= len(bearerPrefix) || !strings.EqualFold(header[:len(bearerPrefix)], bearerPrefix) {
		return false
	}
	got := sha256.Sum256([]byte(header[len(bearerPrefix):]))
	return subtle.ConstantTimeCompare(got[:], want[:]) == 1
}

func (s *server) handleSession(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	writeJSON(w, http.StatusOK, map[string]bool{"ok": true})
}
