package api

import (
	"net/http"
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
	// LastApply is the host installer's last recorded result; omitted when
	// there is none.
	LastApply *update.LastApply `json:"last_apply,omitempty"`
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
	checkedAt := ""
	if !st.CheckedAt.IsZero() {
		checkedAt = st.CheckedAt.UTC().Format(time.RFC3339)
	}
	writeJSON(w, http.StatusOK, updateResponse{
		CurrentVersion:  s.version,
		LatestVersion:   st.LatestVersion,
		UpdateAvailable: st.Err == "" && version.StrictlyNewer(st.LatestVersion, s.version),
		CheckedAt:       checkedAt,
		Error:           st.Err,
		LastApply:       update.ReadLastApply(s.dataDir, nil),
	})
}

// updateApplyResponse is POST /api/update/apply: the accepted target and the
// fact that the host is applying it.
type updateApplyResponse struct {
	TargetVersion string `json:"target_version"`
	Status        string `json:"status"`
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
