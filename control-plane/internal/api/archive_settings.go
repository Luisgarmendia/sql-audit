package api

import (
	"context"
	"net/http"
	"path/filepath"
	"strings"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

// ArchiveStore is the cold archive settings persistence the API needs.
type ArchiveStore interface {
	LoadArchiveSettings(ctx context.Context) (store.ArchiveSettings, error)
	SaveArchiveSettings(ctx context.Context, cfg store.ArchiveSettings) error
}

type archiveSettingsResponse struct {
	Enabled     bool   `json:"enabled"`
	Destination string `json:"destination"`
	// KeyError is set when the archive signing key cannot be opened; archiving
	// cannot be enabled or run until it is fixed.
	KeyError string `json:"key_error,omitempty"`
}

const (
	signingKeyHint        = "restore the original archive-signing.key.enc and master key"
	signingKeyUnavailable = "archive signing key is unavailable (" + signingKeyHint + ")"
)

// keyProblem returns a clear description of why the signing key is unusable,
// or "" when it is fine (or when no data directory is configured).
func (s *server) keyProblem() string {
	if s.dataDir == "" || len(s.smtpKey) == 0 {
		return ""
	}
	if _, err := archive.EnsureKey(s.dataDir, s.smtpKey); err != nil {
		s.log.Error("archive signing key unavailable", "error", err)
		return signingKeyUnavailable
	}
	return ""
}

type archiveSettingsRequest struct {
	Enabled     *bool   `json:"enabled"`
	Destination *string `json:"destination"`
}

func (s *server) handleArchiveSettings(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		cfg, err := s.store.LoadArchiveSettings(r.Context())
		if err != nil {
			s.internalError(w, "load archive settings failed", err)
			return
		}
		writeJSON(w, http.StatusOK, archiveSettingsResponse{Enabled: cfg.Enabled, Destination: cfg.Destination, KeyError: s.keyProblem()})
	case http.MethodPut:
		s.putArchiveSettings(w, r)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

const absolutePathHint = "destination must be an absolute path (a local folder or a UNC share such as \\\\server\\share\\folder)"

func (s *server) putArchiveSettings(w http.ResponseWriter, r *http.Request) {
	var req archiveSettingsRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	if req.Enabled == nil {
		writeError(w, http.StatusBadRequest, "enabled is required")
		return
	}
	dest := ""
	if req.Destination != nil {
		dest = strings.TrimSpace(*req.Destination)
	}
	if *req.Enabled {
		if dest == "" {
			writeError(w, http.StatusBadRequest, "destination is required when archiving is enabled")
			return
		}
		if err := archive.ProbeDir(r.Context(), dest); err != nil {
			writeError(w, http.StatusBadRequest, "destination is not usable: "+err.Error())
			return
		}
		// The signing key must exist before the first export can happen.
		if _, err := archive.EnsureKey(s.dataDir, s.smtpKey); err != nil {
			s.log.Error("archive signing key unavailable", "error", err)
			writeError(w, http.StatusServiceUnavailable, signingKeyUnavailable)
			return
		}
	} else if dest != "" && !filepath.IsAbs(dest) {
		writeError(w, http.StatusBadRequest, absolutePathHint)
		return
	}
	cfg := store.ArchiveSettings{Enabled: *req.Enabled, Destination: dest}
	if err := s.store.SaveArchiveSettings(r.Context(), cfg); err != nil {
		s.internalError(w, "save archive settings failed", err)
		return
	}
	s.publishSettings("archive")
	s.log.Info("archive settings updated", "enabled", cfg.Enabled, "destination", cfg.Destination)
	writeJSON(w, http.StatusOK, archiveSettingsResponse{Enabled: cfg.Enabled, Destination: cfg.Destination})
}

// handleArchivePublicKey serves the archive signing public key as PEM so
// auditors can verify manifests offline.
func (s *server) handleArchivePublicKey(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		methodNotAllowed(w, http.MethodGet)
		return
	}
	key, err := archive.EnsureKey(s.dataDir, s.smtpKey)
	if err != nil {
		s.log.Error("archive signing key unavailable", "error", err)
		writeError(w, http.StatusServiceUnavailable, signingKeyUnavailable)
		return
	}
	w.Header().Set("Content-Type", "application/x-pem-file")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(key.PublicPEM())
}
