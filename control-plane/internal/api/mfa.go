package api

import (
	"context"
	"errors"
	"net/http"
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
)

// MFAStore is the TOTP MFA persistence the API needs.
type MFAStore interface {
	GetMFAEnrollment(ctx context.Context, masterKey []byte, username string) (store.MFAEnrollment, bool, error)
	CreateMFAEnrollment(ctx context.Context, masterKey []byte, username, secret string, recoveryHashes []string, now time.Time) error
	ConfirmMFAEnrollment(ctx context.Context, username string, now time.Time, step int64) (bool, error)
	DeleteMFAEnrollment(ctx context.Context, username string) (bool, error)
	AcceptMFAStep(ctx context.Context, username string, step int64) (bool, error)
	ConsumeMFARecoveryHash(ctx context.Context, username, hash string) (bool, error)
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
	Code string `json:"code"`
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
func matchMFACode(m store.MFAEnrollment, code string, now time.Time) (mfaCodeKind, int64, string) {
	code = strings.TrimSpace(code)
	if code == "" {
		return mfaCodeInvalid, 0, ""
	}
	if step, ok := auth.VerifyTOTP(m.Secret, code, now, m.LastStep); ok {
		return mfaCodeTOTP, step, ""
	}
	if hash, ok := auth.MatchRecoveryHash(m.RecoveryHashes, code); ok {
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
	codes, hashes, err := auth.GenerateRecoveryCodes()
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
	writeJSON(w, http.StatusOK, mfaEnrollResponse{
		Secret:        secret,
		OTPAuthURI:    auth.OTPAuthURI(mfaIssuer, username, secret),
		RecoveryCodes: codes,
	})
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
	m, found, err := s.store.GetMFAEnrollment(r.Context(), s.smtpKey, username)
	if err != nil {
		s.internalError(w, "load mfa enrollment failed", err)
		return
	}
	if !found || !m.Pending {
		writeError(w, http.StatusBadRequest, errMFANoPending)
		return
	}
	now := s.now().UTC()
	step, valid := auth.VerifyTOTP(m.Secret, req.Code, now, m.LastStep)
	if !valid {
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
	m, found, err := s.store.GetMFAEnrollment(r.Context(), s.smtpKey, username)
	if err != nil {
		s.internalError(w, "load mfa enrollment failed", err)
		return
	}
	if !found || m.Pending {
		writeError(w, http.StatusBadRequest, errMFANotEnrolled)
		return
	}
	kind, _, _ := matchMFACode(m, req.Code, s.now().UTC())
	if kind == mfaCodeInvalid {
		writeError(w, http.StatusBadRequest, errMFAInvalidCode)
		return
	}
	if _, err := s.store.DeleteMFAEnrollment(r.Context(), username); err != nil {
		s.internalError(w, "delete mfa enrollment failed", err)
		return
	}
	writeJSON(w, http.StatusOK, mfaEnrolledResponse{Enrolled: false})
}
