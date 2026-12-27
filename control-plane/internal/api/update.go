package api

import (
	"context"
	"io"
	"net/http"
	"strconv"
	"time"

	"github.com/sqlaudit/control-plane/internal/update"
	"github.com/sqlaudit/control-plane/internal/version"
)

// updateResponse is GET /api/update: the cached check result plus the running
// version. It never carries key material, the signature or descriptor bytes.
type updateResponse struct {
	CurrentVersion  string `json:"current_version"`
	LatestVersion   string `json:"latest_version"`
	UpdateAvailable bool   `json:"update_available"`
	CheckedAt       string `json:"checked_at"`
	Error           string `json:"error"`
	// Asset names the release file that updates this host when the release
	// lists per-OS assets (the controld tarball on Linux); omitted otherwise.
	Asset string `json:"asset,omitempty"`
	// LastApply is the host installer's last recorded result; omitted when
	// there is none.
	LastApply *update.LastApply `json:"last_apply,omitempty"`
	// Notes are the published notes of every version newer than the running
	// one, newest first; always an array.
	Notes []update.Release `json:"notes"`
	// CurrentNotes are the notes built into this binary for its own version.
	CurrentNotes *update.Release `json:"current_notes,omitempty"`
	// Installer is the release-signed platform installer descriptor used by
	// the console to verify the installer before offering or saving it.
	Installer *update.ArtifactSignature `json:"installer,omitempty"`
	// Expires is the signed manifest expiry (RFC3339 UTC) and NextKey the
	// optional signed next release signing key.
	Expires string          `json:"expires,omitempty"`
	NextKey *update.NextKey `json:"next_key,omitempty"`
}

// handleUpdate serves GET /api/update.
func (s *server) handleUpdate(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	var st update.Status
	if s.updateStatus != nil {
		st = s.updateStatus()
	}
	s.writeUpdateStatus(w, st)
}

// handleUpdateCheck serves POST /api/update/check: it forces a fresh check
// (the refresh func applies the cooldown) and answers like GET /api/update.
func (s *server) handleUpdateCheck(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	var st update.Status
	switch {
	case s.updateRefresh != nil:
		// A client that gives up must not store a cancelled check as the status.
		st = s.updateRefresh(context.WithoutCancel(r.Context()))
	case s.updateStatus != nil:
		st = s.updateStatus()
	}
	s.writeUpdateStatus(w, st)
}

func (s *server) writeUpdateStatus(w http.ResponseWriter, st update.Status) {
	checkedAt := ""
	if !st.CheckedAt.IsZero() {
		checkedAt = st.CheckedAt.UTC().Format(time.RFC3339)
	}
	goos, goarch := s.updateApplier.Platform()
	asset, hasAsset := st.HostAsset(goos, goarch)
	resp := updateResponse{
		CurrentVersion:  s.version,
		LatestVersion:   st.LatestVersion,
		UpdateAvailable: st.Err == "" && version.StrictlyNewer(st.LatestVersion, s.version) && st.OffersHost(goos, goarch),
		CheckedAt:       checkedAt,
		Error:           st.Err,
		LastApply:       update.ReadLastApply(s.dataDir, nil),
		Notes:           []update.Release{},
		CurrentNotes:    update.InstalledNotes(s.version),
		Installer:       st.InstallerSignature,
		Expires:         st.Expires,
		NextKey:         st.NextKey,
	}
	for _, r := range st.Notes {
		if version.StrictlyNewer(r.Version, s.version) {
			resp.Notes = append(resp.Notes, r)
		}
	}
	if hasAsset && resp.UpdateAvailable {
		resp.Asset = asset.Name
	}
	writeJSON(w, http.StatusOK, resp)
}

// handleUpdateInstaller serves GET /api/update/installer: it streams the
// platform installer of the latest verified release. Nothing is written to
// disk and the body goes through a fixed copy buffer.
func (s *server) handleUpdateInstaller(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	var st update.Status
	if s.updateStatus != nil {
		st = s.updateStatus()
	}
	inst, ok := update.InstallerAsset(s.version, st)
	if !ok {
		s.log.Warn("update installer unavailable", "version", st.LatestVersion, "asset", st.Installer, "status", http.StatusNotFound)
		writeError(w, http.StatusNotFound, "no update available")
		return
	}
	dl, err := s.updateDownloader.Open(r.Context(), inst)
	if err != nil {
		s.log.Warn("update installer upstream failed", "version", inst.Version, "asset", inst.Name, "status", http.StatusBadGateway)
		writeError(w, http.StatusBadGateway, "update download failed")
		return
	}
	defer func() { _ = dl.Close() }()
	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Content-Disposition", `attachment; filename="`+inst.Name+`"`)
	w.Header().Set("Cache-Control", "no-store")
	if sig := st.InstallerSignature; sig != nil {
		w.Header().Set("X-Update-Version", sig.Version)
		w.Header().Set("X-Update-Size", strconv.FormatUint(sig.Size, 10))
		w.Header().Set("X-Update-Sha256", sig.SHA256)
		w.Header().Set("X-Update-Key-Id", sig.KeyID)
		w.Header().Set("X-Update-Signature", sig.Signature)
		if sig.Expires != "" {
			w.Header().Set("X-Update-Expires", sig.Expires)
		}
		if sig.NextKey != nil {
			w.Header().Set("X-Update-Next-Key-Id", sig.NextKey.KeyID)
			w.Header().Set("X-Update-Next-Public-Key", sig.NextKey.PublicKey)
		}
	}
	if dl.Size >= 0 {
		w.Header().Set("Content-Length", strconv.FormatInt(dl.Size, 10))
	}
	w.WriteHeader(http.StatusOK)
	n, err := io.CopyBuffer(w, dl.Body, make([]byte, 32<<10))
	if err != nil {
		s.log.Warn("update installer stream aborted", "version", inst.Version, "asset", inst.Name, "size", n, "status", http.StatusBadGateway)
		return
	}
	s.log.Info("update installer issued", "version", inst.Version, "asset", inst.Name, "size", n, "status", http.StatusOK)
}

// updateApplyResponse is POST /api/update/apply: the accepted target and the
// fact that the host is applying it.
type updateApplyResponse struct {
	TargetVersion string `json:"target_version"`
	Status        string `json:"status"`
	// StagedPath is the verified tarball of a manual (non-Windows) apply.
	StagedPath string `json:"staged_path,omitempty"`
}

// handleUpdateApply serves POST /api/update/apply. It stages and verifies the
// installer before answering, then answers 202 and only afterwards starts it:
// the installer stops controld, so the response must be on the wire first.
func (s *server) handleUpdateApply(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	if s.updateApplier == nil {
		writeError(w, http.StatusConflict, "no update available")
		return
	}
	staged, err := s.updateApplier.Stage(r.Context(), s.version)
	if err != nil {
		s.log.Warn("update apply rejected", "error", err)
		writeError(w, http.StatusConflict, "no update available")
		return
	}
	if staged.Manual {
		// Nothing restarts the host: report the verified file and stop.
		writeJSON(w, http.StatusOK, updateApplyResponse{
			TargetVersion: staged.TargetVersion,
			Status:        "staged",
			StagedPath:    staged.InstallerPath,
		})
		return
	}
	writeJSON(w, http.StatusAccepted, updateApplyResponse{
		TargetVersion: staged.TargetVersion,
		Status:        "applying",
	})
	// Flush the 202 before the installer can stop this process. The staging
	// directory keeps the verified installer for a manual rollback.
	_ = http.NewResponseController(w).Flush()
	if err := staged.Launch(); err != nil {
		s.log.Error("launch update installer failed", "error", err)
	}
}
