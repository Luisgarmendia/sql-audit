package api

import (
	"bytes"
	"database/sql"
	"encoding/json"
	"errors"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

// maxCreateBodyBytes caps the JSON body accepted by POST/PATCH instance routes.
const maxCreateBodyBytes = 64 << 10

// FactoryDeps wires the agent factory into the HTTP API. AgentBinaryDir holds
// the prebuilt agent executables ("agent-bin.exe" for Windows, "agent-bin" for
// Linux); AdvertiseAddr is the https://host:port endpoint agents dial.
type FactoryDeps struct {
	Store          *store.Store
	MasterKey      []byte
	CA             *ca.CA
	AgentBinaryDir string
	AdvertiseAddr  string
}

type createInstanceRequest struct {
	Name        string   `json:"name"`
	ID          string   `json:"id"`
	Host        string   `json:"host"`
	Port        int      `json:"port"`
	Environment string   `json:"environment"`
	SQLUsername string   `json:"sql_username"`
	SQLPassword string   `json:"sql_password"`
	Categories  []string `json:"categories"`
	AuditPath   string   `json:"audit_path"`
	SQLAuth     string   `json:"sql_auth"`
}

type updateInstanceRequest struct {
	Name        *string   `json:"name"`
	Host        *string   `json:"host"`
	Port        *int      `json:"port"`
	Environment *string   `json:"environment"`
	SQLUsername *string   `json:"sql_username"`
	SQLPassword *string   `json:"sql_password"`
	Categories  *[]string `json:"categories"`
	AuditPath   *string   `json:"audit_path"`
	SQLAuth     *string   `json:"sql_auth"`
}

// createdInstanceResponse deliberately has no password or ciphertext field.
type createdInstanceResponse struct {
	ID          string   `json:"id"`
	Name        string   `json:"name"`
	Engine      string   `json:"engine"`
	Host        string   `json:"host"`
	Port        int      `json:"port"`
	Environment string   `json:"environment"`
	SQLUsername string   `json:"sql_username"`
	Categories  []string `json:"categories"`
	AuditPath   string   `json:"audit_path"`
	SQLAuth     string   `json:"sql_auth"`
	CreatedAt   string   `json:"created_at"`
	UpdatedAt   string   `json:"updated_at"`
}

func (s *server) factoryUnavailable(w http.ResponseWriter) bool {
	if s.factory == nil {
		writeError(w, http.StatusServiceUnavailable, "agent factory is not configured")
		return true
	}
	return false
}

// decodeInstanceRequest enforces the JSON content type and 64KiB body cap,
// rejects unknown fields and writes the error response itself on failure.
func decodeInstanceRequest(w http.ResponseWriter, r *http.Request, dst any) bool {
	// A cross-site form or fetch can send text/plain without a CORS preflight;
	// requiring application/json forces a preflight the API never answers.
	mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || mt != "application/json" {
		writeError(w, http.StatusUnsupportedMediaType, "content type must be application/json")
		return false
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxCreateBodyBytes)
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	if err := dec.Decode(dst); err != nil {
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

func toInstanceDetailResponse(inst factory.Instance) createdInstanceResponse {
	return createdInstanceResponse{
		ID: inst.ID, Name: inst.Name, Engine: inst.Engine, Host: inst.Host, Port: inst.Port,
		Environment: inst.Environment, SQLUsername: inst.SQLUsername,
		Categories: splitCategories(inst.Categories),
		AuditPath:  inst.AuditPath, SQLAuth: inst.SQLAuth,
		CreatedAt: inst.CreatedAt.UTC().Format(time.RFC3339Nano),
		UpdatedAt: inst.UpdatedAt.UTC().Format(time.RFC3339Nano),
	}
}

func (s *server) handleCreateInstance(w http.ResponseWriter, r *http.Request) {
	if s.factoryUnavailable(w) {
		return
	}
	var req createInstanceRequest
	if !decodeInstanceRequest(w, r, &req) {
		return
	}
	inst, err := factory.Register(r.Context(), s.factory.Store, s.factory.MasterKey, factory.InstanceInput{
		ID:          req.ID,
		Name:        req.Name,
		Engine:      "sqlserver",
		Host:        req.Host,
		Port:        req.Port,
		Environment: req.Environment,
		SQLUsername: req.SQLUsername,
		SQLPassword: req.SQLPassword,
		Categories:  strings.Join(req.Categories, ","),
		AuditPath:   req.AuditPath,
		SQLAuth:     req.SQLAuth,
	})
	var ve *factory.ValidationError
	switch {
	case errors.As(err, &ve):
		writeError(w, http.StatusBadRequest, ve.Error())
		return
	case errors.Is(err, store.ErrInstanceExists):
		writeError(w, http.StatusConflict, "instance already exists")
		return
	case err != nil:
		s.log.Error("register instance failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	s.log.Info("instance registered", "instance_id", inst.ID)
	writeJSON(w, http.StatusCreated, toInstanceDetailResponse(inst))
}

func (s *server) handleUpdateInstance(w http.ResponseWriter, r *http.Request, id string) {
	if s.factoryUnavailable(w) {
		return
	}
	var req updateInstanceRequest
	if !decodeInstanceRequest(w, r, &req) {
		return
	}
	patch := factory.UpdateInput{
		Name:        req.Name,
		Host:        req.Host,
		Port:        req.Port,
		Environment: req.Environment,
		SQLUsername: req.SQLUsername,
		SQLPassword: req.SQLPassword,
		AuditPath:   req.AuditPath,
		SQLAuth:     req.SQLAuth,
	}
	if req.Categories != nil {
		csv := strings.Join(*req.Categories, ",")
		patch.Categories = &csv
	}
	inst, err := factory.Update(r.Context(), s.factory.Store, s.factory.MasterKey, id, patch)
	var ve *factory.ValidationError
	switch {
	case errors.As(err, &ve):
		writeError(w, http.StatusBadRequest, ve.Error())
		return
	case errors.Is(err, sql.ErrNoRows):
		writeError(w, http.StatusNotFound, "instance not found")
		return
	case err != nil:
		s.log.Error("update instance failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	s.log.Info("instance updated", "instance_id", inst.ID)
	writeJSON(w, http.StatusOK, toInstanceDetailResponse(inst))
}

func (s *server) handleGetInstance(w http.ResponseWriter, r *http.Request, id string) {
	if s.factoryUnavailable(w) {
		return
	}
	inst, err := s.factory.Store.GetInstance(r.Context(), id)
	if errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "instance not found")
		return
	}
	if err != nil {
		s.log.Error("get instance failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, toInstanceDetailResponse(inst))
}

// handleInstanceSub serves PATCH/GET /api/instances/{id},
// /api/instances/{id}/agent-bundle (advanced/manual ZIP),
// /api/instances/{id}/agent-installer (self-contained installer) and
// /api/instances/{id}/scripts[/{name}] (generated T-SQL).
func (s *server) handleInstanceSub(w http.ResponseWriter, r *http.Request) {
	rest := strings.TrimPrefix(r.URL.Path, "/api/instances/")
	id, sub, ok := strings.Cut(rest, "/")
	if !ok {
		if id == "" {
			s.handleNotFound(w, r)
			return
		}
		switch r.Method {
		case http.MethodPatch:
			s.handleUpdateInstance(w, r, id)
		case http.MethodGet:
			s.handleGetInstance(w, r, id)
		default:
			s.handleNotFound(w, r)
		}
		return
	}
	if id != "" && (sub == "revoke" || sub == "certificates") {
		s.handleCertificates(w, r, id, sub == "revoke")
		return
	}
	if id != "" && (sub == "scripts" || strings.HasPrefix(sub, "scripts/")) {
		name := strings.TrimPrefix(sub, "scripts/")
		if sub != "scripts" && (name == "" || strings.Contains(name, "/")) {
			s.handleNotFound(w, r)
			return
		}
		s.handleScripts(w, r, id, name, sub == "scripts")
		return
	}
	if id == "" || (sub != "agent-bundle" && sub != "agent-installer") {
		s.handleNotFound(w, r)
		return
	}
	if !requireGET(w, r) {
		return
	}
	if s.factoryUnavailable(w) {
		return
	}
	if sub == "agent-installer" {
		s.serveInstaller(w, r, id)
		return
	}
	var binName string
	switch r.URL.Query().Get("os") {
	case "windows":
		binName = "agent-bin.exe"
	case "linux":
		binName = "agent-bin"
	default:
		writeError(w, http.StatusBadRequest, "os must be windows or linux")
		return
	}
	osName := r.URL.Query().Get("os")
	if _, err := s.factory.Store.GetInstance(r.Context(), id); errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "instance not found")
		return
	} else if err != nil {
		s.log.Error("get instance failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	binary, ok := s.readAgentBinary(w, id, osName, binName)
	if !ok {
		return
	}
	// Build the whole bundle first so a failure yields a clean JSON error
	// instead of a truncated ZIP.
	var buf bytes.Buffer
	if _, err := factory.PrepareAgent(r.Context(), s.factory.Store, s.factory.CA, factory.Options{
		GRPCAdvertiseAddr: s.factory.AdvertiseAddr,
		AgentBinary:       binary,
		AgentBinaryName:   binName,
		MasterKey:         s.factory.MasterKey,
	}, id, &buf); err != nil {
		s.log.Error("prepare agent failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "failed to prepare agent bundle")
		return
	}
	s.log.Info("agent bundle issued", "instance_id", id, "os", osName)
	w.Header().Set("Content-Type", "application/zip")
	w.Header().Set("Content-Disposition", `attachment; filename="sqlaudit-agent-`+id+`-`+osName+`.zip"`)
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Length", strconv.Itoa(buf.Len()))
	_, _ = w.Write(buf.Bytes())
}

// maxRevokeReasonRunes bounds the revocation reason.
const maxRevokeReasonRunes = 200

type revokeRequest struct {
	Reason string `json:"reason"`
}

type certificateResponse struct {
	Serial        string  `json:"serial"`
	Kind          string  `json:"kind"`
	Identity      string  `json:"identity"`
	NotBefore     string  `json:"not_before"`
	NotAfter      string  `json:"not_after"`
	IssuedAt      string  `json:"issued_at"`
	RevokedAt     *string `json:"revoked_at"`
	RevokedReason *string `json:"revoked_reason"`
}

type certificatesResponse struct {
	InstanceID    string                `json:"instance_id"`
	Revoked       bool                  `json:"revoked"`
	RevokedAt     *string               `json:"revoked_at"`
	RevokedReason *string               `json:"revoked_reason"`
	Certificates  []certificateResponse `json:"certificates"`
}

// handleCertificates serves POST /api/instances/{id}/revoke (revoke) and
// GET /api/instances/{id}/certificates; both are admin only (accessInstances
// denies viewers every sub-path but scripts).
func (s *server) handleCertificates(w http.ResponseWriter, r *http.Request, id string, revoke bool) {
	if revoke {
		if r.Method != http.MethodPost {
			w.Header().Set("Allow", http.MethodPost)
			writeError(w, http.StatusMethodNotAllowed, "method not allowed")
			return
		}
	} else if !requireGET(w, r) {
		return
	}
	if s.factoryUnavailable(w) {
		return
	}
	if revoke {
		var req revokeRequest
		if !decodeInstanceRequest(w, r, &req) {
			return
		}
		reason := strings.TrimSpace(req.Reason)
		if reason == "" {
			writeError(w, http.StatusBadRequest, "reason is required")
			return
		}
		if utf8.RuneCountInString(reason) > maxRevokeReasonRunes {
			writeError(w, http.StatusBadRequest, "reason must be at most 200 characters")
			return
		}
		err := s.factory.Store.RevokeInstance(r.Context(), id, reason, s.now())
		if errors.Is(err, sql.ErrNoRows) {
			writeError(w, http.StatusNotFound, "instance not found")
			return
		}
		if err != nil {
			s.log.Error("revoke instance failed", "instance_id", id, "error", err)
			writeError(w, http.StatusInternalServerError, "internal server error")
			return
		}
		s.log.Info("instance certificates revoked", "instance_id", id)
	}
	inst, err := s.factory.Store.GetInstance(r.Context(), id)
	if errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "instance not found")
		return
	}
	var certs []store.IssuedCert
	if err == nil {
		certs, err = s.factory.Store.ListCertificates(r.Context(), id)
	}
	if err != nil {
		s.log.Error("list certificates failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := certificatesResponse{
		InstanceID: id, Revoked: !inst.RevokedAt.IsZero(), RevokedAt: formatTimePtr(inst.RevokedAt),
		RevokedReason: stringPtrOrNil(inst.RevokedReason), Certificates: make([]certificateResponse, 0, len(certs)),
	}
	for _, c := range certs {
		out.Certificates = append(out.Certificates, certificateResponse{
			Serial: c.Serial, Kind: c.Kind, Identity: c.Identity,
			NotBefore: formatTime(c.NotBefore), NotAfter: formatTime(c.NotAfter), IssuedAt: formatTime(c.IssuedAt),
			RevokedAt: formatTimePtr(c.RevokedAt), RevokedReason: stringPtrOrNil(c.RevokedReason),
		})
	}
	writeJSON(w, http.StatusOK, out)
}

const setupStubName = "sqlaudit-agent-setup.exe"

// agentBinaryPath returns where the agent binary for osName (amd64) is read
// from under dir. The per-platform layout <dir>/<os>-amd64/<name> wins. The
// original flat layout <dir>/<name> is still used for Windows, and for Linux
// only when controld itself runs on linux/amd64 (a flat file carries no
// platform of its own). When neither exists the per-platform path is returned
// so the error names the file an operator should provide.
func agentBinaryPath(dir, osName, binName string) string {
	perPlatform := filepath.Join(dir, osName+"-amd64", binName)
	if fileExists(perPlatform) {
		return perPlatform
	}
	flat := filepath.Join(dir, binName)
	if (osName == factory.OSWindows || (runtime.GOOS == "linux" && runtime.GOARCH == "amd64")) && fileExists(flat) {
		return flat
	}
	return perPlatform
}

func fileExists(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir()
}

// readAgentBinary loads the agent binary for osName or writes the 503 that
// names the platform and the expected file.
func (s *server) readAgentBinary(w http.ResponseWriter, id, osName, binName string) ([]byte, bool) {
	binPath := agentBinaryPath(s.factory.AgentBinaryDir, osName, binName)
	binary, err := os.ReadFile(binPath)
	if err != nil {
		s.log.Error("read agent binary failed", "instance_id", id, "path", binPath, "error", err)
		writeError(w, http.StatusServiceUnavailable, "agent binary for "+osName+"/amd64 not available: expected "+binPath)
		return nil, false
	}
	return binary, true
}

// serveInstaller streams the per-instance installer: the setup stub plus a ZIP
// payload on Windows, a self-extracting .run script on Linux.
func (s *server) serveInstaller(w http.ResponseWriter, r *http.Request, id string) {
	osName := r.URL.Query().Get("os")
	var binName, contentType, filename string
	var stubPath string
	switch osName {
	case factory.OSWindows:
		binName, contentType = "agent-bin.exe", "application/vnd.microsoft.portable-executable"
		filename = "sqlaudit-agent-setup-" + id + ".exe"
		stubPath = filepath.Join(s.factory.AgentBinaryDir, setupStubName)
	case factory.OSLinux:
		binName, contentType = "agent-bin", "application/x-sh"
		filename = "sqlaudit-agent-" + id + ".run"
	default:
		writeError(w, http.StatusBadRequest, "os must be windows or linux")
		return
	}
	if _, err := s.factory.Store.GetInstance(r.Context(), id); errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "instance not found")
		return
	} else if err != nil {
		s.log.Error("get instance failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	var stub []byte
	if stubPath != "" {
		var err error
		if stub, err = os.ReadFile(stubPath); err != nil {
			s.log.Error("read setup stub failed", "instance_id", id, "path", stubPath, "error", err)
			writeError(w, http.StatusServiceUnavailable, "setup stub not available: expected "+stubPath)
			return
		}
	}
	binary, ok := s.readAgentBinary(w, id, osName, binName)
	if !ok {
		return
	}
	var buf bytes.Buffer
	if _, err := factory.PrepareInstaller(r.Context(), s.factory.Store, s.factory.CA, factory.Options{
		GRPCAdvertiseAddr: s.factory.AdvertiseAddr,
		AgentBinary:       binary,
		MasterKey:         s.factory.MasterKey,
		SetupStub:         stub,
	}, id, osName, &buf); err != nil {
		s.log.Error("prepare installer failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "failed to prepare installer")
		return
	}
	s.log.Info("agent installer issued", "instance_id", id, "os", osName)
	w.Header().Set("Content-Type", contentType)
	w.Header().Set("Content-Disposition", `attachment; filename="`+filename+`"`)
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Length", strconv.Itoa(buf.Len()))
	_, _ = w.Write(buf.Bytes())
}

// handleScripts serves GET /api/instances/{id}/scripts (catalog) and
// GET /api/instances/{id}/scripts/{name}?<options> (T-SQL, text/plain).
// name is empty for the catalog; download=1 adds a Content-Disposition header.
func (s *server) handleScripts(w http.ResponseWriter, r *http.Request, id string, name string, list bool) {
	if !requireGET(w, r) {
		return
	}
	if s.factoryUnavailable(w) {
		return
	}
	inst, err := s.factory.Store.GetInstance(r.Context(), id)
	if errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "instance not found")
		return
	}
	if err != nil {
		s.log.Error("get instance failed", "instance_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	if list {
		writeJSON(w, http.StatusOK, factory.Scripts())
		return
	}
	query := r.URL.Query()
	params := make(map[string]string, len(query))
	for k := range query {
		params[k] = query.Get(k)
	}
	var script string
	if name == "server-audit" {
		rules, rerr := s.factory.Store.EffectiveExclusions(r.Context(), id)
		if rerr != nil {
			s.internalError(w, "load exclusions failed", rerr, "instance_id", id)
			return
		}
		script, err = factory.GenerateScriptWithExclusions(inst, name, params, time.Now(), rules)
	} else {
		script, err = factory.GenerateScript(inst, name, params, time.Now())
	}
	var ve *factory.ValidationError
	switch {
	case errors.Is(err, factory.ErrUnknownScript):
		writeError(w, http.StatusNotFound, "script not found")
		return
	case errors.As(err, &ve):
		writeError(w, http.StatusBadRequest, ve.Error())
		return
	case err != nil:
		s.log.Error("generate script failed", "instance_id", id, "script", name, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	if query.Get("download") == "1" {
		w.Header().Set("Content-Disposition", `attachment; filename="sqlaudit-`+id+`-`+name+`.sql"`)
	}
	_, _ = w.Write([]byte(script))
}
