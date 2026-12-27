package api

import (
	"context"
	"errors"
	"net"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	defaultSessionHours = 8
	maxLoginNameLen     = 256
	maxSessionLifetime  = time.Duration(maxSessionHours) * time.Hour

	errLoginNotConfigured = "directory login is not configured"
	errLoginInvalid       = "invalid username or password"
)

type loginRequest struct {
	Username string `json:"username"`
	Password string `json:"password"`
	Code     string `json:"code"`
}

type loginResponse struct {
	Token     string    `json:"token"`
	ExpiresAt string    `json:"expires_at"`
	User      auth.User `json:"user"`
}

type meResponse struct {
	User      auth.User `json:"user"`
	ExpiresAt *string   `json:"expires_at"`
	Method    string    `json:"method"`
}

// directoryConfig loads the stored directory settings; enabled is false when
// directory login is off, never saved or unreadable.
func (s *server) directoryConfig(ctx context.Context) (cfg store.LDAPSettings, enabled bool) {
	cfg, ok, err := s.store.LoadLDAP(ctx, s.smtpKey)
	if err != nil {
		s.log.Error("load directory settings failed", "error", err)
		return store.LDAPSettings{}, false
	}
	return cfg, ok && cfg.Enabled
}

func toAuthConfig(c store.LDAPSettings) auth.Config {
	return auth.Config{
		URL: c.URL, StartTLS: c.StartTLS, InsecureSkipVerify: c.InsecureSkipVerify, CAPEM: c.CAPEM,
		BindDN: c.BindDN, BindPassword: c.BindPassword, BaseDN: c.BaseDN, UserFilter: c.UserFilter,
		AdminGroupDN: c.AdminGroupDN, ViewerGroupDN: c.ViewerGroupDN,
	}
}

func clientIP(r *http.Request) string {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		return r.RemoteAddr
	}
	return host
}

func truncate(s string, n int) string {
	if len(s) > n {
		return s[:n]
	}
	return s
}

// failDelay pads a failed login to the configured floor so unknown users, bad
// passwords and lockouts cost the caller about the same time.
func (s *server) failDelay(ctx context.Context, start time.Time) {
	remain := s.loginDelay - time.Since(start)
	if remain <= 0 {
		return
	}
	t := time.NewTimer(remain)
	defer t.Stop()
	select {
	case <-t.C:
	case <-ctx.Done():
	}
}

// throttleFor picks the per-IP or per-username throttle from the key prefix.
func (s *server) throttleFor(key string) *auth.Throttle {
	if strings.HasPrefix(key, "ip:") {
		return s.ipThrottle
	}
	return s.throttle
}

func (s *server) handleLogin(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	cfg, enabled := s.directoryConfig(r.Context())
	if !enabled {
		writeError(w, http.StatusServiceUnavailable, errLoginNotConfigured)
		return
	}
	var req loginRequest
	if !decodeStrict(w, r, &req, false) {
		return
	}
	start := time.Now()
	ip := clientIP(r)
	name := truncate(auth.NormalizeUsername(req.Username), maxLoginNameLen)
	userKey := "user:" + strings.ToLower(name)
	ipKey := "ip:" + ip
	now := s.now()

	for _, key := range []string{userKey, ipKey} {
		if wait, locked := s.throttleFor(key).Locked(key, now); locked {
			s.log.Warn("login rejected", "event", "login_locked", "username", name, "client_ip", ip, "reason", "locked_out", "retry_after_s", int(wait.Seconds())+1)
			s.failDelay(r.Context(), start)
			w.Header().Set("Retry-After", strconv.Itoa(int(wait.Seconds())+1))
			writeError(w, http.StatusTooManyRequests, "too many failed login attempts; try again later")
			return
		}
	}
	failLog := func(reason string) {
		for _, key := range []string{userKey, ipKey} {
			if locked, d := s.throttleFor(key).Fail(key, now); locked {
				s.log.Warn("login lockout", "event", "login_lockout", "username", name, "client_ip", ip, "reason", "too_many_failures", "scope", key[:strings.Index(key, ":")], "lock_s", int(d.Seconds()))
			}
		}
		s.log.Warn("login failed", "event", "login_failure", "username", name, "client_ip", ip, "reason", reason)
	}
	fail := func(reason string) {
		failLog(reason)
		s.failDelay(r.Context(), start)
		writeError(w, http.StatusUnauthorized, errLoginInvalid)
	}
	// An empty password would be an anonymous bind; never reach the directory.
	if name == "" || req.Password == "" {
		fail("empty_credentials")
		return
	}
	user, err := s.dir.Authenticate(r.Context(), toAuthConfig(cfg), req.Username, req.Password)
	switch {
	case errors.Is(err, auth.ErrAmbiguousUser):
		// Same 401 for the client; the log names the real cause.
		var amb *auth.AmbiguousUserError
		matches := 0
		if errors.As(err, &amb) {
			matches = amb.Matches
		}
		s.log.Error("user filter matched more than one entry; check user_filter", "event", "login_misconfig", "username", name, "client_ip", ip, "matches", matches)
		fail("ambiguous_user_match")
		return
	case errors.Is(err, auth.ErrInvalidCredentials):
		fail("invalid_credentials")
		return
	case errors.Is(err, auth.ErrNotInGroup):
		s.log.Warn("login denied", "event", "login_failure", "username", name, "client_ip", ip, "reason", "not_in_group")
		s.failDelay(r.Context(), start)
		writeError(w, http.StatusForbidden, "user is not in an allowed group")
		return
	case err != nil:
		s.log.Error("login directory error", "event", "login_failure", "username", name, "client_ip", ip, "reason", "directory_error", "error", err)
		if locked, d := s.throttleFor(ipKey).Fail(ipKey, now); locked {
			s.log.Warn("login lockout", "event", "login_lockout", "username", name, "client_ip", ip, "reason", "too_many_failures", "scope", "ip", "lock_s", int(d.Seconds()))
		}
		s.failDelay(r.Context(), start)
		writeError(w, http.StatusBadGateway, "directory unavailable")
		return
	}
	if user.Role != auth.RoleAdmin && user.Role != auth.RoleViewer {
		s.log.Error("login directory returned unknown role", "username", name, "client_ip", ip, "role", user.Role)
		writeError(w, http.StatusBadGateway, "directory unavailable")
		return
	}
	mfaUsername := auth.MFAIdentity(user.Username)
	if enrollment, found, err := s.store.GetMFAEnrollment(r.Context(), s.smtpKey, mfaUsername); err != nil {
		s.log.Error("login mfa check failed", "event", "login_failure", "username", name, "client_ip", ip, "reason", "mfa_error", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	} else if found && !enrollment.Pending {
		code := strings.TrimSpace(req.Code)
		if code == "" {
			s.log.Warn("login failed", "event", "login_failure", "username", name, "client_ip", ip, "reason", "mfa_required")
			s.failDelay(r.Context(), start)
			writeError(w, http.StatusUnauthorized, "mfa_required")
			return
		}
		kind, step, hash := matchMFACode(s.smtpKey, enrollment, code, now)
		accepted := false
		switch kind {
		case mfaCodeTOTP:
			ok, err := s.store.AcceptMFAStep(r.Context(), mfaUsername, step)
			if err != nil {
				s.internalError(w, "accept mfa step failed", err)
				return
			}
			accepted = ok
		case mfaCodeRecovery:
			ok, err := s.store.ConsumeMFARecoveryHash(r.Context(), s.smtpKey, mfaUsername, hash)
			if err != nil {
				s.internalError(w, "consume mfa recovery code failed", err)
				return
			}
			accepted = ok
		}
		if !accepted {
			failLog("mfa_invalid")
			s.failDelay(r.Context(), start)
			writeError(w, http.StatusUnauthorized, "mfa_invalid")
			return
		}
	}
	token, err := auth.NewToken()
	if err != nil {
		s.internalError(w, "create session token failed", err)
		return
	}
	hours := cfg.SessionHours
	if hours <= 0 {
		hours = defaultSessionHours
	}
	if hours > maxSessionHours {
		hours = maxSessionHours
	}
	expires := now.Add(time.Duration(hours) * time.Hour)
	if hard := now.Add(maxSessionLifetime); expires.After(hard) {
		expires = hard
	}
	if err := s.store.CreateSession(r.Context(), store.Session{
		TokenHash: auth.HashToken(token), Username: user.Username, DisplayName: user.DisplayName, Role: user.Role,
		CreatedAt: now, ExpiresAt: expires, LastSeenAt: now,
	}); err != nil {
		s.internalError(w, "create session failed", err)
		return
	}
	s.publishSecurity("session", "created")
	s.throttle.Reset(userKey)
	s.log.Info("login succeeded", "event", "login_success", "username", user.Username, "client_ip", ip, "role", user.Role)
	noStore(w)
	writeJSON(w, http.StatusOK, loginResponse{Token: token, ExpiresAt: formatTime(expires), User: user})
}

func (s *server) handleMe(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	p, ok := principalFrom(r)
	if !ok {
		writeError(w, http.StatusUnauthorized, "unauthorized")
		return
	}
	writeJSON(w, http.StatusOK, meResponse{User: p.user, ExpiresAt: formatTimePtr(p.expiresAt), Method: p.method})
}

func (s *server) handleLogout(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	p, ok := principalFrom(r)
	if !ok {
		writeError(w, http.StatusUnauthorized, "unauthorized")
		return
	}
	if p.tokenHash != "" {
		if err := s.store.DeleteSession(r.Context(), p.tokenHash); err != nil {
			s.internalError(w, "delete session failed", err)
			return
		}
		s.publishSecurity("session", "revoked")
		s.log.Info("logout", "event", "logout", "username", p.user.Username, "client_ip", clientIP(r))
	}
	writeJSON(w, http.StatusOK, map[string]bool{"ok": true})
}
