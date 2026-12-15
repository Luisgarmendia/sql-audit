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
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

// maxCreateBodyBytes caps the JSON body accepted by POST /api/instances.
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

func (s *server) handleCreateInstance(w http.ResponseWriter, r *http.Request) {
	if s.factoryUnavailable(w) {
		return
	}
	// A cross-site form or fetch can send text/plain without a CORS preflight;
	// requiring application/json forces a preflight the API never answers.
	mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || mt != "application/json" {
		writeError(w, http.StatusUnsupportedMediaType, "content type must be application/json")
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxCreateBodyBytes)
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	var req createInstanceRequest
	if err := dec.Decode(&req); err != nil {
		var tooBig *http.MaxBytesError
		if errors.As(err, &tooBig) {
			writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
			return
		}
		writeError(w, http.StatusBadRequest, "invalid JSON body")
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
	writeJSON(w, http.StatusCreated, createdInstanceResponse{
		ID: inst.ID, Name: inst.Name, Engine: inst.Engine, Host: inst.Host, Port: inst.Port,
		Environment: inst.Environment, SQLUsername: inst.SQLUsername,
		Categories: splitCategories(inst.Categories),
		AuditPath:  inst.AuditPath, SQLAuth: inst.SQLAuth,
		CreatedAt: inst.CreatedAt.UTC().Format(time.RFC3339Nano),
		UpdatedAt: inst.UpdatedAt.UTC().Format(time.RFC3339Nano),
	})
}

// handleInstanceSub serves /api/instances/{id}/agent-bundle.
func (s *server) handleInstanceSub(w http.ResponseWriter, r *http.Request) {
	rest := strings.TrimPrefix(r.URL.Path, "/api/instances/")
	id, sub, ok := strings.Cut(rest, "/")
	if !ok || id == "" || sub != "agent-bundle" {
		s.handleNotFound(w, r)
		return
	}
	if !requireGET(w, r) {
		return
	}
	if s.factoryUnavailable(w) {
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
	binPath := filepath.Join(s.factory.AgentBinaryDir, binName)
	binary, err := os.ReadFile(binPath)
	if err != nil {
		s.log.Error("read agent binary failed", "instance_id", id, "path", binPath, "error", err)
		writeError(w, http.StatusServiceUnavailable, "agent binary not available: expected "+binPath)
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
