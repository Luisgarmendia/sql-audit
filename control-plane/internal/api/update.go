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
	})
}
