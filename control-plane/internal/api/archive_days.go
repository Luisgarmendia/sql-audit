package api

import (
	"context"
	"crypto/ed25519"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

// ArchiveUnitStore is the archived day bookkeeping the archive management
// endpoints need.
type ArchiveUnitStore interface {
	ListArchiveUnits(ctx context.Context, limit, offset int) ([]store.ArchivedSegment, int, error)
	ArchiveUnitsInRange(ctx context.Context, fromDay, toDay string) ([]store.ArchivedSegment, error)
	PutArchivedUnit(ctx context.Context, u store.ArchivedSegment) error
}

type archiveUnitResponse struct {
	Day        string  `json:"day"`
	Segment    int     `json:"segment"`
	Rows       int64   `json:"rows"`
	Bytes      int64   `json:"bytes"`
	Status     string  `json:"status"`
	Reason     string  `json:"reason"`
	VerifiedAt *string `json:"verified_at"`
	Path       string  `json:"path"`
}

func toArchiveUnitResponse(u store.ArchivedSegment) archiveUnitResponse {
	return archiveUnitResponse{Day: u.Day, Segment: u.Seq, Rows: u.Rows, Bytes: u.Bytes, Status: u.Status, Reason: u.Reason,
		VerifiedAt: formatTimePtr(u.VerifiedAt), Path: u.Path}
}

type archiveDaysResponse struct {
	Items  []archiveUnitResponse `json:"items"`
	Total  int                   `json:"total"`
	Limit  int                   `json:"limit"`
	Offset int                   `json:"offset"`
}

// handleArchiveDays serves GET /api/archive/days: archived days and late
// segments, newest first, paginated with limit and offset like /api/events.
func (s *server) handleArchiveDays(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	limit, offset := store.DefaultEventLimit, 0
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 {
			writeError(w, http.StatusBadRequest, "limit must be a positive integer")
			return
		}
		limit = min(n, store.MaxEventLimit)
	}
	if v := q.Get("offset"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			writeError(w, http.StatusBadRequest, "offset must be a non-negative integer")
			return
		}
		offset = n
	}
	units, total, err := s.store.ListArchiveUnits(r.Context(), limit, offset)
	if err != nil {
		s.internalError(w, "list archive days failed", err)
		return
	}
	items := make([]archiveUnitResponse, 0, len(units))
	for _, u := range units {
		items = append(items, toArchiveUnitResponse(u))
	}
	writeJSON(w, http.StatusOK, archiveDaysResponse{Items: items, Total: total, Limit: limit, Offset: offset})
}

// archiveKey returns the archive signing key; it writes the error response
// and returns nil when the key cannot be opened.
func (s *server) archiveKey(w http.ResponseWriter) *archive.Key {
	key, err := archive.EnsureKey(s.dataDir, s.smtpKey)
	if err != nil {
		s.log.Error("archive signing key unavailable", "error", err)
		writeError(w, http.StatusServiceUnavailable, "archive signing key is unavailable: "+err.Error()+" ("+signingKeyHint+")")
		return nil
	}
	return key
}

// verifyArchiveUnit checks a recorded unit against its files: signature, key
// id, SHA-256 and row count, and that the hash equals the one recorded when
// the file was exported.
func verifyArchiveUnit(u store.ArchivedSegment, pub ed25519.PublicKey) (archive.Manifest, error) {
	m, err := archive.VerifySegment(archive.DestOf(u.Path), u.Day, u.Seq, pub)
	if err == nil && u.SHA256 != "" && m.SHA256 != u.SHA256 {
		err = fmt.Errorf("archive file hash %s differs from the recorded %s", m.SHA256, u.SHA256)
	}
	return m, err
}

type archiveVerifyFile struct {
	archiveUnitResponse
	OK    bool   `json:"ok"`
	Error string `json:"error,omitempty"`
	// Skipped is "not exported" for a unit that never produced files: there is
	// nothing to verify and its record is left untouched.
	Skipped string `json:"skipped,omitempty"`
}

type archiveVerifyResponse struct {
	Day   string              `json:"day"`
	OK    bool                `json:"ok"`
	Files []archiveVerifyFile `json:"files"`
}

// handleArchiveDaySub serves POST /api/archive/days/{day}/verify.
func (s *server) handleArchiveDaySub(w http.ResponseWriter, r *http.Request) {
	day, rest, _ := strings.Cut(strings.TrimPrefix(r.URL.Path, "/api/archive/days/"), "/")
	if rest != "verify" {
		s.handleNotFound(w, r)
		return
	}
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	if t, err := time.Parse("2006-01-02", day); err != nil || len(day) != 10 || t.Format("2006-01-02") != day {
		writeError(w, http.StatusBadRequest, "day must be YYYY-MM-DD")
		return
	}
	units, err := s.store.ArchiveUnitsInRange(r.Context(), day, day)
	if err != nil {
		s.internalError(w, "list archive units failed", err)
		return
	}
	if len(units) == 0 {
		writeError(w, http.StatusNotFound, "no archived files for "+day)
		return
	}
	key := s.archiveKey(w)
	if key == nil {
		return
	}
	now := s.now().UTC()
	resp := archiveVerifyResponse{Day: day, OK: true, Files: make([]archiveVerifyFile, 0, len(units))}
	for _, u := range units {
		if u.Rows == 0 && u.Path == "" {
			resp.Files = append(resp.Files, archiveVerifyFile{archiveUnitResponse: toArchiveUnitResponse(u), Skipped: "not exported"})
			continue
		}
		_, verr := verifyArchiveUnit(u, key.Public())
		if verr == nil {
			u.VerifiedAt, u.Reason = now, ""
			// A unit that failed after being verified is good again: the
			// retention job finishes removing its events from the database.
			if u.Status == store.ArchiveStatusFailed && u.Rows > 0 {
				u.Status = store.ArchiveStatusVerified
			}
		} else {
			u.Status, u.Reason = store.ArchiveStatusFailed, "verification failed: "+verr.Error()
			resp.OK = false
			s.log.Error("archive verification failed", "day", u.Day, "segment", u.Seq, "path", u.Path, "error", verr)
		}
		if err := s.store.PutArchivedUnit(r.Context(), u); err != nil {
			s.internalError(w, "update archived day failed", err)
			return
		}
		f := archiveVerifyFile{archiveUnitResponse: toArchiveUnitResponse(u), OK: verr == nil}
		if verr != nil {
			f.Error = verr.Error()
		}
		resp.Files = append(resp.Files, f)
	}
	writeJSON(w, http.StatusOK, resp)
}
