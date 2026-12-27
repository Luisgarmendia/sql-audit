package api

import (
	"context"
	"crypto/x509"
	"errors"
	"net/http"
	"net/url"
	"strings"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/netguard"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	defaultLDAPURL       = "ldaps://dc.example.com:636"
	maxSessionHours      = 168
	errLDAPStoreMissing  = "directory settings storage is not available"
	errLDAPNotConfigured = "directory is not configured"

	minGroupQueryLen = 2
	maxGroupQueryLen = 128
	maxGroupResults  = 25
)

// ldapTargetCheck resolves and vets the saved LDAP host. Package tests replace
// it through a test-only helper to keep fake directory fixtures working.
var ldapTargetCheck = netguard.ValidateHostForService

// LDAPStore is the directory settings persistence the API needs.
type LDAPStore interface {
	LoadLDAP(ctx context.Context, masterKey []byte) (store.LDAPSettings, bool, error)
	SaveLDAP(ctx context.Context, masterKey []byte, cfg store.LDAPSettings) error
}

type ldapResponse struct {
	Enabled            bool   `json:"enabled"`
	URL                string `json:"url"`
	StartTLS           bool   `json:"start_tls"`
	InsecureSkipVerify bool   `json:"insecure_skip_verify"`
	CAPEM              string `json:"ca_pem"`
	BindDN             string `json:"bind_dn"`
	BindPasswordSet    bool   `json:"bind_password_set"`
	BaseDN             string `json:"base_dn"`
	UserFilter         string `json:"user_filter"`
	AdminGroupDN       string `json:"admin_group_dn"`
	ViewerGroupDN      string `json:"viewer_group_dn"`
	SessionHours       int    `json:"session_hours"`
}

type ldapPutRequest struct {
	Enabled            *bool   `json:"enabled"`
	URL                *string `json:"url"`
	StartTLS           *bool   `json:"start_tls"`
	InsecureSkipVerify *bool   `json:"insecure_skip_verify"`
	CAPEM              *string `json:"ca_pem"`
	BindDN             *string `json:"bind_dn"`
	BindPassword       *string `json:"bind_password"`
	BaseDN             *string `json:"base_dn"`
	UserFilter         *string `json:"user_filter"`
	AdminGroupDN       *string `json:"admin_group_dn"`
	ViewerGroupDN      *string `json:"viewer_group_dn"`
	SessionHours       *int    `json:"session_hours"`
}

type ldapTestRequest struct {
	Username string `json:"username"`
	Password string `json:"password"`
}

func ldapDefaults() store.LDAPSettings {
	return store.LDAPSettings{URL: defaultLDAPURL, UserFilter: auth.DefaultUserFilter, SessionHours: defaultSessionHours}
}

// ldapView never carries the bind password, only whether one is set.
func ldapView(c store.LDAPSettings) ldapResponse {
	return ldapResponse{
		Enabled: c.Enabled, URL: c.URL, StartTLS: c.StartTLS, InsecureSkipVerify: c.InsecureSkipVerify,
		CAPEM: c.CAPEM, BindDN: c.BindDN, BindPasswordSet: c.BindPassword != "", BaseDN: c.BaseDN,
		UserFilter: c.UserFilter, AdminGroupDN: c.AdminGroupDN, ViewerGroupDN: c.ViewerGroupDN,
		SessionHours: c.SessionHours,
	}
}

func (s *server) currentLDAP(ctx context.Context) (store.LDAPSettings, bool, error) {
	cur, ok, err := s.store.LoadLDAP(ctx, s.smtpKey)
	if err != nil {
		return store.LDAPSettings{}, false, err
	}
	if !ok {
		return ldapDefaults(), false, nil
	}
	return cur, true, nil
}

func (s *server) handleLDAPSettings(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		cur, _, err := s.currentLDAP(r.Context())
		if err != nil {
			s.internalError(w, "load directory settings failed", err)
			return
		}
		writeJSON(w, http.StatusOK, ldapView(cur))
	case http.MethodPut:
		s.putLDAP(w, r)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

func (s *server) putLDAP(w http.ResponseWriter, r *http.Request) {
	var req ldapPutRequest
	if !decodeStrict(w, r, &req, false) {
		return
	}
	s.ldapMu.Lock()
	defer s.ldapMu.Unlock()
	cur, _, err := s.currentLDAP(r.Context())
	if err != nil {
		s.internalError(w, "load directory settings failed", err)
		return
	}
	if req == (ldapPutRequest{}) {
		writeJSON(w, http.StatusOK, ldapView(cur))
		return
	}
	next := cur
	if req.Enabled != nil {
		next.Enabled = *req.Enabled
	}
	if req.URL != nil {
		next.URL = strings.TrimSpace(*req.URL)
	}
	if req.StartTLS != nil {
		next.StartTLS = *req.StartTLS
	}
	if req.InsecureSkipVerify != nil {
		next.InsecureSkipVerify = *req.InsecureSkipVerify
	}
	if req.CAPEM != nil {
		next.CAPEM = strings.TrimSpace(*req.CAPEM)
	}
	if req.BindDN != nil {
		next.BindDN = strings.TrimSpace(*req.BindDN)
	}
	if req.BaseDN != nil {
		next.BaseDN = strings.TrimSpace(*req.BaseDN)
	}
	if req.UserFilter != nil {
		next.UserFilter = strings.TrimSpace(*req.UserFilter)
		if next.UserFilter == "" {
			next.UserFilter = auth.DefaultUserFilter
		}
	}
	if req.AdminGroupDN != nil {
		next.AdminGroupDN = strings.TrimSpace(*req.AdminGroupDN)
	}
	if req.ViewerGroupDN != nil {
		next.ViewerGroupDN = strings.TrimSpace(*req.ViewerGroupDN)
	}
	if req.SessionHours != nil {
		next.SessionHours = *req.SessionHours
	}
	if req.BindPassword != nil && *req.BindPassword != "" {
		next.BindPassword = *req.BindPassword
	}
	if msg := validateLDAP(r.Context(), next); msg != "" {
		writeError(w, http.StatusBadRequest, msg)
		return
	}
	// Same rule as SMTP: a stored secret must not be re-sent to a new endpoint
	// or identity without the operator providing it again.
	if cur.BindPassword != "" && (req.BindPassword == nil || *req.BindPassword == "") &&
		(next.URL != cur.URL || next.BindDN != cur.BindDN) {
		writeError(w, http.StatusBadRequest, "bind_password required when url or bind_dn changes")
		return
	}
	if len(s.smtpKey) == 0 {
		writeError(w, http.StatusServiceUnavailable, errLDAPStoreMissing)
		return
	}
	if err := s.store.SaveLDAP(r.Context(), s.smtpKey, next); err != nil {
		s.internalError(w, "save directory settings failed", err)
		return
	}
	s.publishSettings("ldap")
	s.publishSecurity("ldap", "updated")
	s.log.Info("directory settings updated", "enabled", next.Enabled, "url", next.URL, "start_tls", next.StartTLS, "insecure_skip_verify", next.InsecureSkipVerify)
	writeJSON(w, http.StatusOK, ldapView(next))
}

// validateLDAP returns a client-facing message for the first invalid field.
func validateLDAP(ctx context.Context, c store.LDAPSettings) string {
	if c.URL != "" || c.Enabled {
		if err := auth.ValidateURL(c.URL, c.StartTLS); err != nil {
			return err.Error()
		}
		if c.URL != "" {
			u, err := url.Parse(c.URL)
			if err != nil || u.Hostname() == "" {
				return "url must be ldaps://host[:port] or ldap://host[:port] with start_tls"
			}
			if err := ldapTargetCheck(ctx, u.Hostname()); err != nil {
				return err.Error()
			}
		}
	}
	if !strings.Contains(c.UserFilter, "{username}") {
		return "user_filter must contain {username}"
	}
	if c.CAPEM != "" && !x509.NewCertPool().AppendCertsFromPEM([]byte(c.CAPEM)) {
		return "ca_pem must contain a PEM certificate"
	}
	if c.SessionHours < 1 || c.SessionHours > maxSessionHours {
		return "session_hours must be between 1 and 168"
	}
	if c.Enabled {
		if c.BaseDN == "" {
			return "base_dn is required when enabled"
		}
		if c.AdminGroupDN == "" && c.ViewerGroupDN == "" {
			return "admin_group_dn or viewer_group_dn is required when enabled"
		}
	}
	return ""
}

type ldapTestResponse struct {
	OK   bool      `json:"ok"`
	User auth.User `json:"user"`
}

// directoryErrorMessage maps a stable directory error code to a curated text
// safe to show to administrators; raw causes stay in the server log only.
func directoryErrorMessage(code string) string {
	switch code {
	case auth.CodeUnreachable:
		return "the directory server could not be reached"
	case auth.CodeTLS:
		return "the directory TLS connection failed"
	case auth.CodeBindFailed:
		return "the directory server rejected the bind credentials"
	default:
		return "the directory request failed"
	}
}

// handleLDAPTest checks a directory account against the saved settings, even
// while login is disabled, so an admin can verify them before enabling.
func (s *server) handleLDAPTest(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	var req ldapTestRequest
	if !decodeStrict(w, r, &req, false) {
		return
	}
	cur, found, err := s.currentLDAP(r.Context())
	if err != nil {
		s.internalError(w, "load directory settings failed", err)
		return
	}
	if !found || cur.URL == "" || cur.BaseDN == "" {
		writeCodedError(w, http.StatusBadRequest, errLDAPNotConfigured, "not_configured")
		return
	}
	if req.Password == "" || strings.TrimSpace(req.Username) == "" {
		writeCodedError(w, http.StatusBadRequest, "username and password are required", "credentials_required")
		return
	}
	user, err := s.dir.Authenticate(r.Context(), toAuthConfig(cur), req.Username, req.Password)
	switch {
	case errors.Is(err, auth.ErrAmbiguousUser):
		writeCodedError(w, http.StatusBadRequest, "user filter matched more than one entry; check user_filter", "ambiguous_user")
	case errors.Is(err, auth.ErrInvalidCredentials):
		writeCodedError(w, http.StatusUnauthorized, errLoginInvalid, "invalid_credentials")
	case errors.Is(err, auth.ErrNotInGroup):
		writeCodedError(w, http.StatusForbidden, "user is not in an allowed group", "not_in_group")
	case err != nil:
		s.log.Warn("directory test failed", "error", err)
		code := auth.ErrorCode(err)
		writeCodedError(w, http.StatusBadGateway, directoryErrorMessage(code), code, auth.CertHosts(err)...)
	default:
		writeJSON(w, http.StatusOK, ldapTestResponse{OK: true, User: user})
	}
}

type ldapGroupsResponse struct {
	Groups    []auth.Group `json:"groups"`
	Truncated bool         `json:"truncated"`
}

// handleLDAPGroups lists directory groups whose name contains the "q" query,
// using the saved server and service-account settings, so the operator picks
// groups that exist instead of typing DNs.
func (s *server) handleLDAPGroups(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		methodNotAllowed(w, http.MethodGet)
		return
	}
	query := strings.TrimSpace(r.URL.Query().Get("q"))
	if utf8.RuneCountInString(query) < minGroupQueryLen {
		writeCodedError(w, http.StatusBadRequest, "query must be at least 2 characters", "query_too_short")
		return
	}
	if utf8.RuneCountInString(query) > maxGroupQueryLen {
		writeCodedError(w, http.StatusBadRequest, "query must be at most 128 characters", "query_too_long")
		return
	}
	cur, found, err := s.currentLDAP(r.Context())
	if err != nil {
		s.internalError(w, "load directory settings failed", err)
		return
	}
	if !found || cur.URL == "" || cur.BaseDN == "" {
		writeCodedError(w, http.StatusBadRequest, errLDAPNotConfigured, "not_configured")
		return
	}
	searcher, ok := s.dir.(auth.GroupSearcher)
	if !ok {
		writeCodedError(w, http.StatusServiceUnavailable, "directory group search is not available", "unavailable")
		return
	}
	// Ask for one more than the cap to know whether results were cut off.
	groups, err := searcher.SearchGroups(r.Context(), toAuthConfig(cur), query, maxGroupResults+1)
	if err != nil {
		s.log.Warn("directory group search failed", "error", err)
		code := auth.ErrorCode(err)
		writeCodedError(w, http.StatusBadGateway, directoryErrorMessage(code), code, auth.CertHosts(err)...)
		return
	}
	out := ldapGroupsResponse{Groups: groups}
	if out.Groups == nil {
		out.Groups = []auth.Group{}
	}
	if len(out.Groups) > maxGroupResults {
		out.Groups, out.Truncated = out.Groups[:maxGroupResults], true
	}
	writeJSON(w, http.StatusOK, out)
}
