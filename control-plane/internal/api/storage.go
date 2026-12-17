package api

import (
	"archive/zip"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/backup"
	"github.com/sqlaudit/control-plane/internal/store"
)

// StorageStore is the retention and backup persistence the API needs.
type StorageStore interface {
	StorageStats(ctx context.Context) (events int64, dbBytes, walBytes int64, oldest, newest *time.Time, err error)
	RetentionDays(ctx context.Context) (int, error)
	SetRetentionDays(ctx context.Context, days int) error
	SnapshotTo(path string) error
}

type storageResponse struct {
	Events        int64   `json:"events"`
	DBBytes       int64   `json:"db_bytes"`
	WALBytes      int64   `json:"wal_bytes"`
	OldestEventAt *string `json:"oldest_event_at"`
	NewestEventAt *string `json:"newest_event_at"`
	RetentionDays int     `json:"retention_days"`
}

type retentionResponse struct {
	RetentionDays int `json:"retention_days"`
}

type retentionPatchRequest struct {
	RetentionDays json.RawMessage `json:"retention_days"`
}

type backupManifest struct {
	Version   string                  `json:"version"`
	CreatedAt string                  `json:"created_at"`
	Files     map[string]backupFileMD `json:"files"`
}

type backupFileMD struct {
	Size   int64  `json:"size"`
	SHA256 string `json:"sha256"`
}

func formatStorageTime(t *time.Time) *string {
	if t == nil {
		return nil
	}
	s := t.UTC().Format(time.RFC3339)
	return &s
}

func (s *server) handleStorage(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		events, dbBytes, walBytes, oldest, newest, err := s.store.StorageStats(r.Context())
		if err != nil {
			s.internalError(w, "storage stats failed", err)
			return
		}
		days, err := s.store.RetentionDays(r.Context())
		if err != nil {
			s.internalError(w, "read retention days failed", err)
			return
		}
		writeJSON(w, http.StatusOK, storageResponse{
			Events: events, DBBytes: dbBytes, WALBytes: walBytes,
			OldestEventAt: formatStorageTime(oldest), NewestEventAt: formatStorageTime(newest),
			RetentionDays: days,
		})
	case http.MethodPatch:
		days, ok := decodeRetentionPatch(w, r)
		if !ok {
			return
		}
		if err := s.store.SetRetentionDays(r.Context(), days); err != nil {
			s.internalError(w, "set retention days failed", err)
			return
		}
		s.log.Info("retention days updated", "retention_days", days)
		writeJSON(w, http.StatusOK, retentionResponse{RetentionDays: days})
	default:
		methodNotAllowed(w, "GET, PATCH")
	}
}

func decodeRetentionPatch(w http.ResponseWriter, r *http.Request) (int, bool) {
	mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || mt != "application/json" {
		writeError(w, http.StatusUnsupportedMediaType, "content type must be application/json")
		return 0, false
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxCreateBodyBytes)
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	var req retentionPatchRequest
	if err := dec.Decode(&req); err != nil {
		var tooBig *http.MaxBytesError
		if errors.As(err, &tooBig) {
			writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
			return 0, false
		}
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return 0, false
	}
	raw := strings.TrimSpace(string(req.RetentionDays))
	if raw == "" || raw == "null" {
		writeError(w, http.StatusBadRequest, "retention_days is required")
		return 0, false
	}
	var days int
	if err := json.Unmarshal(req.RetentionDays, &days); err != nil {
		writeError(w, http.StatusBadRequest, "retention_days must be an integer")
		return 0, false
	}
	if days < 0 {
		writeError(w, http.StatusBadRequest, "retention_days must be 0 or a positive integer")
		return 0, false
	}
	return days, true
}

type backupRequest struct {
	Passphrase string `json:"passphrase"`
}

func (s *server) handleBackup(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxCreateBodyBytes)
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	var req backupRequest
	if err := dec.Decode(&req); err != nil {
		var tooBig *http.MaxBytesError
		if errors.As(err, &tooBig) {
			writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
			return
		}
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return
	}
	switch n := utf8.RuneCountInString(req.Passphrase); {
	case n < backup.MinPassphraseLen:
		writeError(w, http.StatusBadRequest, "passphrase must be at least 12 characters")
		return
	case n > backup.MaxPassphraseLen:
		writeError(w, http.StatusBadRequest, "passphrase must be at most 1024 characters")
		return
	}
	zipData, err := s.buildBackup(r.Context())
	if err != nil {
		s.log.Error("build backup failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	data, err := backup.Encrypt(zipData, req.Passphrase)
	if err != nil {
		s.log.Error("encrypt backup failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	filename := "sqlaudit-backup-" + time.Now().UTC().Format("20060102-150405") + ".sqlbackup"
	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Content-Disposition", `attachment; filename="`+filename+`"`)
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Length", strconv.Itoa(len(data)))
	w.WriteHeader(http.StatusOK)
	_, _ = w.Write(data)
}

func (s *server) buildBackup(ctx context.Context) ([]byte, error) {
	if strings.TrimSpace(s.dataDir) == "" {
		return nil, errors.New("data directory is not configured")
	}
	tmpDir, err := os.MkdirTemp("", "sqlaudit-backup-")
	if err != nil {
		return nil, fmt.Errorf("create temp dir: %w", err)
	}
	defer os.RemoveAll(tmpDir)
	snapPath := filepath.Join(tmpDir, "controld.db")
	if err := s.store.SnapshotTo(snapPath); err != nil {
		return nil, fmt.Errorf("snapshot database: %w", err)
	}
	files := map[string][]byte{}
	snapData, err := os.ReadFile(snapPath)
	if err != nil {
		return nil, fmt.Errorf("read snapshot: %w", err)
	}
	files["controld.db"] = snapData
	for _, name := range []string{"ca.crt", "ca.key.enc"} {
		data, err := os.ReadFile(filepath.Join(s.dataDir, name))
		if err != nil {
			return nil, fmt.Errorf("read %s: %w", name, err)
		}
		files[name] = data
	}
	masterData, err := os.ReadFile(filepath.Join(s.dataDir, "master.key"))
	switch {
	case err == nil:
		files["master.key"] = masterData
	case errors.Is(err, os.ErrNotExist):
	default:
		return nil, fmt.Errorf("read master.key: %w", err)
	}

	manifest := backupManifest{
		Version:   s.version,
		CreatedAt: time.Now().UTC().Format(time.RFC3339),
		Files:     make(map[string]backupFileMD, len(files)),
	}
	for name, data := range files {
		sum := sha256.Sum256(data)
		manifest.Files[name] = backupFileMD{Size: int64(len(data)), SHA256: hex.EncodeToString(sum[:])}
	}
	manifestData, err := json.Marshal(manifest)
	if err != nil {
		return nil, fmt.Errorf("encode manifest: %w", err)
	}

	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	addEntry := func(name string, data []byte) error {
		w, err := zw.Create(name)
		if err != nil {
			return err
		}
		_, err = w.Write(data)
		return err
	}
	for _, name := range []string{"controld.db", "ca.crt", "ca.key.enc", "master.key"} {
		data, ok := files[name]
		if !ok {
			continue
		}
		if err := addEntry(name, data); err != nil {
			_ = zw.Close()
			return nil, fmt.Errorf("add %s to backup: %w", name, err)
		}
	}
	if err := addEntry("manifest.json", manifestData); err != nil {
		_ = zw.Close()
		return nil, fmt.Errorf("add manifest to backup: %w", err)
	}
	if err := zw.Close(); err != nil {
		return nil, fmt.Errorf("finish backup zip: %w", err)
	}
	return buf.Bytes(), nil
}

// Ensure the store satisfies the storage API contract.
var _ StorageStore = (*store.Store)(nil)
