package api

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/textproto"
	"strings"

	"github.com/sqlaudit/control-plane/internal/netguard"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	defaultSMTPPort = 587
	defaultSMTPTLS  = "starttls"
)

// SMTPStore is the SMTP settings persistence the API needs.
type SMTPStore interface {
	SaveSMTP(ctx context.Context, masterKey []byte, cfg store.SMTPSettings) error
	ClearSMTP(ctx context.Context) error
}

type smtpResponse struct {
	Host        string `json:"host"`
	Port        int    `json:"port"`
	User        string `json:"user"`
	PasswordSet bool   `json:"password_set"`
	From        string `json:"from"`
	TLS         string `json:"tls"`
	LoadError   bool   `json:"load_error,omitempty"`
}

const errSMTPUnavailable = "smtp settings unavailable; restart controld after fixing the database"

// smtpTargetCheck resolves and vets the configured SMTP host. Package tests
// replace it through a test-only helper to keep loopback fixtures working.
var smtpTargetCheck = netguard.ValidateHostForService

type smtpPutRequest struct {
	Host     *string `json:"host"`
	Port     *int    `json:"port"`
	User     *string `json:"user"`
	Password *string `json:"password"`
	From     *string `json:"from"`
	TLS      *string `json:"tls"`
}

type smtpTestRequest struct {
	To string `json:"to"`
}

func smtpView(cfg rules.SMTPConfig) smtpResponse {
	out := smtpResponse{Host: cfg.Host, Port: cfg.Port, User: cfg.User, PasswordSet: cfg.Password != "", From: cfg.From, TLS: cfg.TLS}
	if out.Port == 0 {
		out.Port = defaultSMTPPort
	}
	if out.TLS == "" {
		out.TLS = defaultSMTPTLS
	}
	return out
}

func effectivePort(p int) int {
	if p == 0 {
		return defaultSMTPPort
	}
	return p
}

func decodeStrict(w http.ResponseWriter, r *http.Request, dst any, allowEmpty bool) bool {
	r.Body = http.MaxBytesReader(w, r.Body, maxCreateBodyBytes)
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
		if allowEmpty && errors.Is(err, io.EOF) {
			return true
		}
		var tooBig *http.MaxBytesError
		if errors.As(err, &tooBig) {
			writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
			return false
		}
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return false
	}
	return true
}

func (s *server) handleSMTPSettings(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		view := smtpView(s.smtp.Get())
		view.LoadError = s.smtp.LoadFailed()
		writeJSON(w, http.StatusOK, view)
	case http.MethodPut:
		s.putSMTP(w, r)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

func (s *server) putSMTP(w http.ResponseWriter, r *http.Request) {
	var req smtpPutRequest
	if !decodeStrict(w, r, &req, false) {
		return
	}
	s.smtpMu.Lock()
	defer s.smtpMu.Unlock()
	// While the stored settings are unreadable only an explicit clear is
	// safe; anything else could overwrite the stored password with an empty one.
	if s.smtp.LoadFailed() && (req.Host == nil || *req.Host != "") {
		writeError(w, http.StatusServiceUnavailable, errSMTPUnavailable)
		return
	}
	cur := s.smtp.Get()
	if req == (smtpPutRequest{}) {
		writeJSON(w, http.StatusOK, smtpView(cur))
		return
	}
	next := cur
	if req.Host != nil {
		next.Host = strings.TrimSpace(*req.Host)
		if next.Host == "" && *req.Host != "" {
			writeError(w, http.StatusBadRequest, "host must not be blank")
			return
		}
	}
	if req.Port != nil {
		if *req.Port < 1 || *req.Port > 65535 {
			writeError(w, http.StatusBadRequest, "port must be between 1 and 65535")
			return
		}
		next.Port = *req.Port
	}
	if req.User != nil {
		next.User = strings.TrimSpace(*req.User)
	}
	if req.From != nil {
		next.From = strings.TrimSpace(*req.From)
	}
	if req.TLS != nil {
		mode := strings.ToLower(strings.TrimSpace(*req.TLS))
		if mode == "" {
			mode = defaultSMTPTLS
		}
		if mode != "starttls" && mode != "tls" && mode != "none" {
			writeError(w, http.StatusBadRequest, "tls must be starttls, tls or none")
			return
		}
		next.TLS = mode
	}
	if req.Password != nil && *req.Password != "" {
		next.Password = *req.Password
	}
	if next.Host == "" {
		if err := s.store.ClearSMTP(r.Context()); err != nil {
			s.internalError(w, "clear smtp settings failed", err)
			return
		}
		s.smtp.Set(rules.SMTPConfig{})
		s.smtp.ClearLoadFailed()
		s.publishSettings("smtp")
		s.log.Info("smtp settings cleared")
		writeJSON(w, http.StatusOK, smtpView(rules.SMTPConfig{}))
		return
	}
	if next.Port == 0 {
		next.Port = defaultSMTPPort
	}
	if cur.Password != "" && (req.Password == nil || *req.Password == "") &&
		(next.Host != cur.Host || next.Port != effectivePort(cur.Port) || next.User != cur.User) {
		writeError(w, http.StatusBadRequest, "password required when host, port or user changes")
		return
	}
	if next.TLS == "" {
		next.TLS = defaultSMTPTLS
	}
	if req.Host != nil && next.Host != "" {
		if err := smtpTargetCheck(r.Context(), next.Host); err != nil {
			writeError(w, http.StatusBadRequest, "host is not an allowed outbound target")
			return
		}
	}
	if len(s.smtpKey) == 0 {
		writeError(w, http.StatusServiceUnavailable, "smtp settings storage is not available")
		return
	}
	if err := s.store.SaveSMTP(r.Context(), s.smtpKey, store.SMTPSettings{
		Host: next.Host, Port: next.Port, User: next.User, Password: next.Password, From: next.From, TLS: next.TLS,
	}); err != nil {
		s.internalError(w, "save smtp settings failed", err)
		return
	}
	s.smtp.Set(next)
	s.publishSettings("smtp")
	s.log.Info("smtp settings updated", "host", next.Host, "port", next.Port, "tls", next.TLS)
	writeJSON(w, http.StatusOK, smtpView(next))
}

func (s *server) handleSMTPTest(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, "POST")
		return
	}
	var req smtpTestRequest
	if !decodeStrict(w, r, &req, true) {
		return
	}
	if s.smtp.LoadFailed() {
		writeError(w, http.StatusServiceUnavailable, errSMTPUnavailable)
		return
	}
	cfg := s.smtp.Get()
	if strings.TrimSpace(cfg.Host) == "" {
		writeError(w, http.StatusBadRequest, "SMTP is not configured")
		return
	}
	if err := smtpTargetCheck(r.Context(), cfg.Host); err != nil {
		writeError(w, http.StatusBadRequest, "SMTP host is not an allowed outbound target")
		return
	}
	to := strings.TrimSpace(req.To)
	if to == "" {
		to = strings.TrimSpace(cfg.From)
	}
	if to == "" {
		to = strings.TrimSpace(cfg.User)
	}
	if to == "" {
		writeError(w, http.StatusBadRequest, "no recipient: provide to, or configure from or user")
		return
	}
	if err := rules.ValidateEmailTargets(to); err != nil {
		writeError(w, http.StatusBadRequest, "to must be a comma-separated list of valid email addresses")
		return
	}
	if err := rules.SendTestEmailLang(r.Context(), cfg, to, s.languageFor(r)); err != nil {
		category := "send failed"
		var sf *rules.SMTPFailure
		if errors.As(err, &sf) {
			category = sf.Category
		}
		// Server text can echo credentials in any encoding, so log only the
		// safe category and the numeric reply code.
		attrs := []any{"category", category}
		var tpErr *textproto.Error
		if errors.As(err, &tpErr) {
			attrs = append(attrs, "code", tpErr.Code)
		}
		s.log.Warn("smtp test email failed", attrs...)
		writeError(w, http.StatusBadGateway, "SMTP test failed: "+category)
		return
	}
	writeJSON(w, http.StatusOK, map[string]bool{"ok": true})
}
