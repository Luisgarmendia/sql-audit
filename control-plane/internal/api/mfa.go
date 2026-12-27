package api

import (
	"context"
	"errors"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	mfaIssuer              = "SQL Audit"
	errMFADirectorySession = "mfa requires a directory session"
	errMFAAlreadyEnrolled  = "mfa is already enrolled"
	errMFANoPending        = "no pending enrollment"
	errMFAInvalidCode      = "invalid code"
	errMFANotEnrolled      = "mfa is not enrolled"
	errMFATooManyAttempts  = "too many failed attempts; try again later"
)

var errMFADirectoryDisabled = errors.New("directory login is not configured")

// MFAStore is the TOTP MFA persistence the API needs.
type MFAStore interface {
	GetMFAEnrollment(ctx context.Context, masterKey []byte, username string) (store.MFAEnrollment, bool, error)
	CreateMFAEnrollment(ctx context.Context, masterKey []byte, username, secret string, recoveryHashes []string, now time.Time) error
	ConfirmMFAEnrollment(ctx context.Context, username string, now time.Time, step int64) (bool, error)
	DeleteMFAEnrollment(ctx context.Context, username string) (bool, error)
	AcceptMFAStep(ctx context.Context, username string, step int64) (bool, error)
	ConsumeMFARecoveryHash(ctx context.Context, masterKey []byte, username, hash string) (bool, error)
}

type mfaStatusResponse struct {
	Enrolled bool `json:"enrolled"`
	Pending  bool `json:"pending"`
}

type mfaEnrollResponse struct {
	Secret        string   `json:"secret"`
	OTPAuthURI    string   `json:"otpauth_uri"`
	RecoveryCodes []string `json:"recovery_codes"`
}

type mfaCodeRequest struct {
	Code     string `json:"code"`
	Password string `json:"password"`
}

type mfaEnrolledResponse struct {
	Enrolled bool `json:"enrolled"`
}

type mfaCodeKind int

const (
	mfaCodeInvalid mfaCodeKind = iota
	mfaCodeTOTP
	mfaCodeRecovery
)

// matchMFACode reports whether code is a valid current TOTP code or an unused
// recovery code, without changing stored state.
func matchMFACode(masterKey []byte, m store.MFAEnrollment, code string, now time.Time) (mfaCodeKind, int64, string) {
	code = strings.TrimSpace(code)
	if code == "" {
		return mfaCodeInvalid, 0, ""
	}
	if step, ok := auth.VerifyTOTP(m.Secret, code, now, m.LastStep); ok {
		return mfaCodeTOTP, step, ""
	}
	if hash, ok := auth.MatchRecoveryHash(masterKey, m.RecoveryHashes, code); ok {
		return mfaCodeRecovery, 0, hash
	}
	return mfaCodeInvalid, 0, ""
}

// requireMFADirectorySession rejects admin tokens, API tokens and anything
// else that is not an LDAP directory session.
func (s *server) requireMFADirectorySession(w http.ResponseWriter, r *http.Request) (string, bool) {
	p, ok := principalFrom(r)
	if !ok {
		writeError(w, http.StatusUnauthorized, "unauthorized")
		return "", false
	}
	if p.method != methodLDAP {
		writeError(w, http.StatusForbidden, errMFADirectorySession)
		return "", false
	}
	username := auth.MFAIdentity(p.user.Username)
	if username == "" {
		writeError(w, http.StatusForbidden, errMFADirectorySession)
		return "", false
	}
	return username, true
}

func (s *server) handleMFA(w http.ResponseWriter, r *http.Request) {
	username, ok := s.requireMFADirectorySession(w, r)
	if !ok {
		return
	}
	if r.Method != http.MethodGet {
		methodNotAllowed(w, http.MethodGet)
		return
	}
	m, found, err := s.store.GetMFAEnrollment(r.Context(), s.smtpKey, username)
	if err != nil {
		s.internalError(w, "load mfa enrollment failed", err)
		return
	}
	writeJSON(w, http.StatusOK, mfaStatusResponse{Enrolled: found && !m.Pending, Pending: found && m.Pending})
}

func (s *server) handleMFAEnroll(w http.ResponseWriter, r *http.Request) {
	username, ok := s.requireMFADirectorySession(w, r)
	if !ok {
		return
	}
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	secret, err := auth.GenerateTOTPSecret()
	if err != nil {
		s.internalError(w, "generate mfa secret failed", err)
		return
	}
	codes, hashes, err := auth.GenerateRecoveryCodes(s.smtpKey)
	if err != nil {
		s.internalError(w, "generate mfa recovery codes failed", err)
		return
	}
	if err := s.store.CreateMFAEnrollment(r.Context(), s.smtpKey, username, secret, hashes, s.now().UTC()); err != nil {
		if errors.Is(err, store.ErrMFAAlreadyEnrolled) {
			writeError(w, http.StatusConflict, errMFAAlreadyEnrolled)
			return
		}
		s.internalError(w, "create mfa enrollment failed", err)
		return
	}
	s.publishSecurity("mfa", "created")
	noStore(w)
	writeJSON(w, http.StatusOK, mfaEnrollResponse{
		Secret:        secret,
		OTPAuthURI:    auth.OTPAuthURI(mfaIssuer, username, secret),
		RecoveryCodes: codes,
	})
}

func (s *server) mfaThrottleKeys(username string, r *http.Request) (userKey, ipKey, ip string) {
	ip = clientIP(r)
	return "user:" + strings.ToLower(username), "ip:" + ip, ip
}

func (s *server) mfaLocked(w http.ResponseWriter, username, ip, userKey, ipKey string, now time.Time) bool {
	for _, key := range []string{userKey, ipKey} {
		if wait, locked := s.throttleFor(key).Locked(key, now); locked {
			retry := int(wait.Seconds()) + 1
			s.log.Warn("mfa re-auth rejected", "event", "mfa_locked", "username", username, "client_ip", ip, "reason", "locked_out", "retry_after_s", retry)
			w.Header().Set("Retry-After", strconv.Itoa(retry))
			writeError(w, http.StatusTooManyRequests, errMFATooManyAttempts)
			return true
		}
	}
	return false
}

func (s *server) mfaFail(username, ip, userKey, ipKey, reason string, now time.Time) {
	for _, key := range []string{userKey, ipKey} {
		if locked, d := s.throttleFor(key).Fail(key, now); locked {
			s.log.Warn("mfa re-auth lockout", "event", "mfa_lockout", "username", username, "client_ip", ip, "reason", "too_many_failures", "scope", key[:strings.Index(key, ":")], "lock_s", int(d.Seconds()))
		}
	}
	s.log.Warn("mfa re-auth failed", "event", "mfa_failure", "username", username, "client_ip", ip, "reason", reason)
}

// checkMFAPassword verifies the account password again through the directory,
// the same way login does.
func (s *server) checkMFAPassword(ctx context.Context, username, password string) error {
	cfg, enabled := s.directoryConfig(ctx)
	if !enabled {
		return errMFADirectoryDisabled
	}
	if strings.TrimSpace(password) == "" {
		return auth.ErrInvalidCredentials
	}
	_, err := s.dir.Authenticate(ctx, toAuthConfig(cfg), username, password)
	return err
}

// requireMFAPassword verifies the password again and charges rejected
// credentials to the user and IP auth throttles. It writes the error itself.
func (s *server) requireMFAPassword(w http.ResponseWriter, r *http.Request, username string, req mfaCodeRequest, userKey, ipKey, ip string, now time.Time) bool {
	err := s.checkMFAPassword(r.Context(), username, req.Password)
	switch {
	case err == nil:
		return true
	case errors.Is(err, errMFADirectoryDisabled):
		writeError(w, http.StatusServiceUnavailable, errLoginNotConfigured)
		return false
	case errors.Is(err, auth.ErrInvalidCredentials):
		s.mfaFail(username, ip, userKey, ipKey, "invalid_password", now)
		writeError(w, http.StatusUnauthorized, errLoginInvalid)
		return false
	case errors.Is(err, auth.ErrNotInGroup):
		s.mfaFail(username, ip, userKey, ipKey, "not_in_group", now)
		writeError(w, http.StatusForbidden, "user is not in an allowed group")
		return false
	default:
		s.log.Error("mfa re-authentication directory error", "event", "mfa_failure", "username", username, "client_ip", ip, "reason", "directory_error", "error", err)
		writeError(w, http.StatusBadGateway, "directory unavailable")
		return false
	}
}

func (s *server) handleMFAConfirm(w http.ResponseWriter, r *http.Request) {
	username, ok := s.requireMFADirectorySession(w, r)
	if !ok {
		return
	}
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	var req mfaCodeRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	now := s.now().UTC()
	userKey, ipKey, ip := s.mfaThrottleKeys(username, r)
	if s.mfaLocked(w, username, ip, userKey, ipKey, now) {
		return
	}
	if !s.requireMFAPassword(w, r, username, req, userKey, ipKey, ip, now) {
		return
	}
	m, found, err := s.store.GetMFAEnrollment(r.Context(), s.smtpKey, username)
	if err != nil {
		s.internalError(w, "load mfa enrollment failed", err)
		return
	}
	if !found || !m.Pending {
		writeError(w, http.StatusBadRequest, errMFANoPending)
		return
	}
	step, valid := auth.VerifyTOTP(m.Secret, req.Code, now, m.LastStep)
	if !valid {
		s.mfaFail(username, ip, userKey, ipKey, "invalid_code", now)
		writeError(w, http.StatusBadRequest, errMFAInvalidCode)
		return
	}
	confirmed, err := s.store.ConfirmMFAEnrollment(r.Context(), username, now, step)
	if err != nil {
		s.internalError(w, "confirm mfa enrollment failed", err)
		return
	}
	if !confirmed {
		writeError(w, http.StatusBadRequest, errMFANoPending)
		return
	}
	s.publishSecurity("mfa", "updated")
	s.throttle.Reset(userKey)
	writeJSON(w, http.StatusOK, mfaEnrolledResponse{Enrolled: true})
}

func (s *server) handleMFADisable(w http.ResponseWriter, r *http.Request) {
	username, ok := s.requireMFADirectorySession(w, r)
	if !ok {
		return
	}
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	var req mfaCodeRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	now := s.now().UTC()
	userKey, ipKey, ip := s.mfaThrottleKeys(username, r)
	if s.mfaLocked(w, username, ip, userKey, ipKey, now) {
		return
	}
	if !s.requireMFAPassword(w, r, username, req, userKey, ipKey, ip, now) {
		return
	}
	m, found, err := s.store.GetMFAEnrollment(r.Context(), s.smtpKey, username)
	if err != nil {
		s.internalError(w, "load mfa enrollment failed", err)
		return
	}
	if !found || m.Pending {
		writeError(w, http.StatusBadRequest, errMFANotEnrolled)
		return
	}
	kind, _, _ := matchMFACode(s.smtpKey, m, req.Code, now)
	if kind == mfaCodeInvalid {
		s.mfaFail(username, ip, userKey, ipKey, "invalid_code", now)
		writeError(w, http.StatusBadRequest, errMFAInvalidCode)
		return
	}
	deleted, err := s.store.DeleteMFAEnrollment(r.Context(), username)
	if err != nil {
		s.internalError(w, "delete mfa enrollment failed", err)
		return
	}
	if deleted {
		s.publishSecurity("mfa", "deleted")
	}
	s.throttle.Reset(userKey)
	writeJSON(w, http.StatusOK, mfaEnrolledResponse{Enrolled: false})
}
