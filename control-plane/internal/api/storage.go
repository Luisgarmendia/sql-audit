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
	"io"
	"log/slog"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/backup"
	"github.com/sqlaudit/control-plane/internal/config"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/version"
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
	// SearchIndexState is building, ready or unavailable; SearchIndexPercent is
	// the 0-100 build progress. Both are omitted by stores without a search index.
	SearchIndexState   string `json:"search_index_state,omitempty"`
	SearchIndexPercent *int   `json:"search_index_percent,omitempty"`
	// ArchiveLateRows counts events of already archived days still in SQLite,
	// waiting for the next retention run to archive them in a late segment.
	ArchiveLateRows *int64 `json:"archive_late_rows,omitempty"`
}

// archiveLateReporter is implemented by stores with the cold archive tables.
type archiveLateReporter interface {
	PendingLateRows(ctx context.Context) (int64, error)
}

// searchIndexReporter is implemented by stores that maintain the full-text index.
type searchIndexReporter interface {
	SearchIndexStatus(ctx context.Context) (store.SearchIndexStatus, error)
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
		resp := storageResponse{
			Events: events, DBBytes: dbBytes, WALBytes: walBytes,
			OldestEventAt: formatStorageTime(oldest), NewestEventAt: formatStorageTime(newest),
			RetentionDays: days,
		}
		if rep, ok := s.store.(searchIndexReporter); ok {
			st, err := rep.SearchIndexStatus(r.Context())
			if err != nil {
				s.internalError(w, "read search index status failed", err)
				return
			}
			resp.SearchIndexState = st.State
			resp.SearchIndexPercent = &st.Percent
		}
		if rep, ok := s.store.(archiveLateReporter); ok {
			n, err := rep.PendingLateRows(r.Context())
			if err != nil {
				s.internalError(w, "read pending late archive rows failed", err)
				return
			}
			resp.ArchiveLateRows = &n
		}
		writeJSON(w, http.StatusOK, resp)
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
		writeError(w, http.StatusBadRequest, "retention_days (hot days) must be an integer between 0 and "+strconv.Itoa(store.MaxRetentionDays))
		return 0, false
	}
	if days < 0 || days > store.MaxRetentionDays {
		writeError(w, http.StatusBadRequest, fmt.Sprintf("retention_days (hot days) must be an integer between 0 and %d; 0 keeps everything", store.MaxRetentionDays))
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
	if err := dec.Decode(&struct{}{}); !errors.Is(err, io.EOF) {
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
	built, err := BuildBackupArchive(r.Context(), s.store, s.dataDir, s.log)
	if err != nil {
		s.log.Error("build backup failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	defer built.Remove()

	cipherFile, err := os.CreateTemp(filepath.Dir(built.Path), "backup-*.sqlbackup")
	if err != nil {
		s.log.Error("create backup temp file failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	cipherPath := cipherFile.Name()
	if err := cipherFile.Close(); err != nil {
		_ = os.Remove(cipherPath)
		s.log.Error("prepare backup temp file failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	if err := backup.EncryptFile(built.Path, cipherPath, req.Passphrase); err != nil {
		s.log.Error("encrypt backup failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	dataFile, err := os.Open(cipherPath)
	if err != nil {
		s.log.Error("open backup failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	defer dataFile.Close()
	info, err := dataFile.Stat()
	if err != nil {
		s.log.Error("stat backup failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
		return
	}
	filename := "sqlaudit-backup-" + time.Now().UTC().Format("20060102-150405") + ".sqlbackup"
	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Content-Disposition", `attachment; filename="`+filename+`"`)
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Length", strconv.FormatInt(info.Size(), 10))
	w.WriteHeader(http.StatusOK)
	_, _ = io.Copy(w, dataFile)
}

const (
	backupStagingPrefix = "backup-staging-"
	backupStagingMaxAge = time.Hour
)

// removeStaleBackupStaging removes leftover staging directories (for example
// after a crash) older than backupStagingMaxAge. Best effort.
func removeStaleBackupStaging(dataDir string, now time.Time) {
	entries, err := os.ReadDir(dataDir)
	if err != nil {
		return
	}
	for _, e := range entries {
		if !e.IsDir() || !strings.HasPrefix(e.Name(), backupStagingPrefix) {
			continue
		}
		info, err := e.Info()
		if err != nil || now.Sub(info.ModTime()) < backupStagingMaxAge {
			continue
		}
		_ = os.RemoveAll(filepath.Join(dataDir, e.Name()))
	}
}

// BackupArchive is a built plaintext backup ZIP in a private staging
// directory inside the data directory. Call Remove once it is no longer
// needed.
type BackupArchive struct {
	Path string
	dir  string
}

// Remove deletes the private staging directory holding the archive.
func (a *BackupArchive) Remove() error {
	if a == nil || a.dir == "" {
		return nil
	}
	if err := os.RemoveAll(a.dir); err != nil {
		return err
	}
	a.dir = ""
	return nil
}

// BackupArchiveStore is the persistence BuildBackupArchive needs.
type BackupArchiveStore interface {
	StorageStats(ctx context.Context) (events int64, dbBytes, walBytes int64, oldest, newest *time.Time, err error)
	SnapshotTo(path string) error
}

// BuildBackupArchive builds the unencrypted backup ZIP shared by the download
// endpoint and scheduled/run-now backups: a consistent database snapshot, the
// CA key files and the allow-listed data-directory files with a manifest. The
// ZIP is written to disk in a private staging directory; its path is returned
// and the caller must call Remove.
func BuildBackupArchive(ctx context.Context, st BackupArchiveStore, dataDir string, log *slog.Logger) (*BackupArchive, error) {
	if strings.TrimSpace(dataDir) == "" {
		return nil, errors.New("data directory is not configured")
	}
	if _, _, _, _, _, err := st.StorageStats(ctx); err != nil {
		return nil, fmt.Errorf("read database size: %w", err)
	}
	removeStaleBackupStaging(dataDir, time.Now())

	stage, err := os.MkdirTemp(dataDir, backupStagingPrefix)
	if err != nil {
		return nil, fmt.Errorf("create staging dir: %w", err)
	}
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.RemoveAll(stage)
		}
	}()
	if err := os.Chmod(stage, 0o700); err != nil {
		return nil, fmt.Errorf("secure staging dir: %w", err)
	}
	snapPath := filepath.Join(stage, "controld.db")
	if err := st.SnapshotTo(snapPath); err != nil {
		return nil, fmt.Errorf("snapshot database: %w", err)
	}
	if err := os.Chmod(snapPath, 0o600); err != nil {
		return nil, fmt.Errorf("secure snapshot: %w", err)
	}
	zipPath := filepath.Join(stage, "backup.zip")
	if err := writeBackupZip(dataDir, snapPath, zipPath); err != nil {
		return nil, err
	}
	_ = os.Remove(snapPath)
	cleanup = false
	return &BackupArchive{Path: zipPath, dir: stage}, nil
}

func writeBackupZip(dataDir, snapPath, zipPath string) error {
	manifest := backupManifest{
		Version:   version.Current(),
		CreatedAt: time.Now().UTC().Format(time.RFC3339),
		Files:     map[string]backupFileMD{},
	}
	zipFile, err := os.OpenFile(zipPath, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return fmt.Errorf("create backup archive: %w", err)
	}
	closed := false
	defer func() {
		if !closed {
			_ = zipFile.Close()
		}
	}()
	zw := zip.NewWriter(zipFile)
	// addFile streams r into the archive and records its size and hash.
	addFile := func(name string, r io.Reader, listed bool) error {
		w, err := zw.Create(name)
		if err != nil {
			return err
		}
		h := sha256.New()
		n, err := io.Copy(io.MultiWriter(w, h), r)
		if err != nil {
			return err
		}
		if listed {
			manifest.Files[name] = backupFileMD{Size: n, SHA256: hex.EncodeToString(h.Sum(nil))}
		}
		return nil
	}
	addPath := func(name, path string) error {
		f, err := os.Open(path)
		if err != nil {
			return err
		}
		defer f.Close()
		return addFile(name, f, true)
	}

	if err := addPath("controld.db", snapPath); err != nil {
		return fmt.Errorf("add snapshot to backup: %w", err)
	}
	for _, name := range []string{"ca.crt", "ca.key.enc"} {
		if err := addPath(name, filepath.Join(dataDir, name)); err != nil {
			return fmt.Errorf("add %s to backup: %w", name, err)
		}
	}
	// The sealed archive signing key exists once archiving was set up or
	// controld started with it; older data directories simply lack it.
	switch err := addPath(archive.KeyFileName, filepath.Join(dataDir, archive.KeyFileName)); {
	case err == nil, errors.Is(err, os.ErrNotExist):
	default:
		return fmt.Errorf("add %s to backup: %w", archive.KeyFileName, err)
	}
	// The raw key goes inside the (passphrase-encrypted) backup so a restore
	// on another machine works. It is read through config because on Windows
	// it is stored DPAPI-protected; the machine-bound .dpapi file is never
	// included.
	switch key, err := config.ReadMasterKeyFile(dataDir); {
	case err == nil:
		if err := addFile("master.key", bytes.NewReader(key), true); err != nil {
			return fmt.Errorf("add master.key to backup: %w", err)
		}
	case !errors.Is(err, os.ErrNotExist):
		return fmt.Errorf("add master.key to backup: %w", err)
	}
	manifestData, err := json.Marshal(manifest)
	if err != nil {
		return fmt.Errorf("encode manifest: %w", err)
	}
	if err := addFile("manifest.json", bytes.NewReader(manifestData), false); err != nil {
		return fmt.Errorf("add manifest to backup: %w", err)
	}
	if err := zw.Close(); err != nil {
		return fmt.Errorf("finish backup zip: %w", err)
	}
	if err := zipFile.Sync(); err != nil {
		return fmt.Errorf("sync backup archive: %w", err)
	}
	if err := zipFile.Close(); err != nil {
		return fmt.Errorf("close backup archive: %w", err)
	}
	closed = true
	return nil
}

// Ensure the store satisfies the storage API contract.
var _ StorageStore = (*store.Store)(nil)
