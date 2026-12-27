package api

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/sqlaudit/control-plane/internal/backup"
	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

// BackupScheduleStore is the scheduled backup persistence the API needs.
type BackupScheduleStore interface {
	LoadBackupSchedule(ctx context.Context) (store.BackupSchedule, error)
	SaveBackupSchedule(ctx context.Context, s store.BackupSchedule) error
	SaveBackupScheduleState(ctx context.Context, state store.BackupRunState) error
}

// BackupRunStore is the persistence RunBackup needs: archive building plus the
// persisted schedule state for the last run outcome.
type BackupRunStore interface {
	BackupArchiveStore
	LoadBackupSchedule(ctx context.Context) (store.BackupSchedule, error)
	SaveBackupScheduleState(ctx context.Context, state store.BackupRunState) error
}

const backupPassphraseEnv = "CONTROLD_BACKUP_PASSPHRASE"

const backupFilePattern = `^sqlaudit-backup-\d{8}-\d{6}\.sqlbackup$`

var backupFileNameRE = regexp.MustCompile(backupFilePattern)

var (
	// ErrBackupAlreadyRunning reports another backup in progress in this process.
	ErrBackupAlreadyRunning = errors.New("a backup is already running")
	// ErrBackupPassphraseMissing reports a missing or blank scheduled-backup passphrase.
	ErrBackupPassphraseMissing = errors.New("backup passphrase is not configured")
	// ErrBackupDestinationMissing reports an unconfigured backup destination.
	ErrBackupDestinationMissing = errors.New("backup destination is not configured")
)

// backupRunMu serialises run-now and scheduled backups in this process.
var backupRunMu sync.Mutex

// BackupRunResult describes a backup file created by RunBackup.
type BackupRunResult struct {
	Name      string
	SizeBytes int64
	CreatedAt time.Time
}

func backupPassphraseConfigured() bool {
	return strings.TrimSpace(os.Getenv(backupPassphraseEnv)) != ""
}

type backupScheduleRequest struct {
	Enabled        *bool              `json:"enabled"`
	Cadence        *string            `json:"cadence"`
	Weekday        optionalField[int] `json:"weekday"`
	TimeOfDay      *string            `json:"time_of_day"`
	Destination    *string            `json:"destination"`
	RetentionCount *int               `json:"retention_count"`
}

type backupScheduleResponse struct {
	Enabled              bool    `json:"enabled"`
	Cadence              string  `json:"cadence"`
	Weekday              *int    `json:"weekday"`
	TimeOfDay            string  `json:"time_of_day"`
	Destination          string  `json:"destination"`
	RetentionCount       int     `json:"retention_count"`
	PassphraseConfigured bool    `json:"passphrase_configured"`
	Timezone             string  `json:"timezone"`
	LastRunAt            *string `json:"last_run_at"`
	LastStatus           string  `json:"last_status"`
	LastError            string  `json:"last_error"`
	LastFile             string  `json:"last_file"`
}

type backupFileResponse struct {
	Name      string `json:"name"`
	SizeBytes int64  `json:"size_bytes"`
	CreatedAt string `json:"created_at"`
}

type backupsResponse struct {
	Directory string               `json:"directory"`
	Backups   []backupFileResponse `json:"backups"`
}

func (s *server) backupScheduleView(ctx context.Context, sc store.BackupSchedule) (backupScheduleResponse, error) {
	_, zone, err := reports.PlatformLocation(ctx, s.store, s.log)
	if err != nil {
		return backupScheduleResponse{}, err
	}
	var lastRun *string
	if sc.LastRunAt != nil {
		v := sc.LastRunAt.UTC().Format(time.RFC3339)
		lastRun = &v
	}
	return backupScheduleResponse{
		Enabled: sc.Enabled, Cadence: sc.Cadence, Weekday: sc.Weekday,
		TimeOfDay: sc.TimeOfDay, Destination: sc.Destination, RetentionCount: sc.RetentionCount,
		PassphraseConfigured: backupPassphraseConfigured(), Timezone: zone,
		LastRunAt: lastRun, LastStatus: sc.LastStatus, LastError: sc.LastError, LastFile: sc.LastFile,
	}, nil
}

func (s *server) handleBackupSchedule(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		sc, err := s.store.LoadBackupSchedule(r.Context())
		if err != nil {
			s.internalError(w, "load backup schedule failed", err)
			return
		}
		resp, err := s.backupScheduleView(r.Context(), sc)
		if err != nil {
			s.internalError(w, "load backup schedule timezone failed", err)
			return
		}
		writeJSON(w, http.StatusOK, resp)
	case http.MethodPut:
		s.putBackupSchedule(w, r)
	default:
		methodNotAllowed(w, "GET, PUT")
	}
}

func (s *server) putBackupSchedule(w http.ResponseWriter, r *http.Request) {
	var req backupScheduleRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	existing, err := s.store.LoadBackupSchedule(r.Context())
	if err != nil {
		s.internalError(w, "load backup schedule failed", err)
		return
	}
	sc := store.BackupSchedule{
		Enabled:        req.Enabled != nil && *req.Enabled,
		Cadence:        valueOr(req.Cadence),
		TimeOfDay:      valueOr(req.TimeOfDay),
		Destination:    valueOr(req.Destination),
		RetentionCount: existing.RetentionCount,
	}
	if req.RetentionCount != nil {
		sc.RetentionCount = *req.RetentionCount
	}
	if req.Weekday.set {
		sc.Weekday = req.Weekday.value
	}
	if err := store.ValidateBackupSchedule(&sc); err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	if msg := validateBackupDestination(sc.Destination); msg != "" {
		writeError(w, http.StatusBadRequest, msg)
		return
	}
	if err := s.store.SaveBackupSchedule(r.Context(), sc); err != nil {
		if errors.Is(err, store.ErrInvalidBackupSchedule) {
			writeError(w, http.StatusBadRequest, err.Error())
		} else {
			s.internalError(w, "save backup schedule failed", err)
		}
		return
	}
	s.publishSettings("backup")
	saved, err := s.store.LoadBackupSchedule(r.Context())
	if err != nil {
		s.internalError(w, "load backup schedule failed", err)
		return
	}
	s.log.Info("backup schedule updated", "enabled", saved.Enabled, "cadence", saved.Cadence,
		"time_of_day", saved.TimeOfDay, "destination", saved.Destination, "retention_count", saved.RetentionCount)
	resp, err := s.backupScheduleView(r.Context(), saved)
	if err != nil {
		s.internalError(w, "load backup schedule timezone failed", err)
		return
	}
	writeJSON(w, http.StatusOK, resp)
}

func validateBackupDestination(dest string) string {
	if info, err := os.Stat(dest); err != nil || !info.IsDir() {
		return "destination must be an existing directory"
	}
	f, err := os.CreateTemp(dest, ".sqlaudit-write-check-*")
	if err != nil {
		return "destination directory is not writable"
	}
	name := f.Name()
	_ = f.Close()
	_ = os.Remove(name)
	return ""
}

func (s *server) handleBackups(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	sc, err := s.store.LoadBackupSchedule(r.Context())
	if err != nil {
		s.internalError(w, "load backup schedule failed", err)
		return
	}
	dir := strings.TrimSpace(sc.Destination)
	if dir == "" {
		writeJSON(w, http.StatusOK, backupsResponse{Directory: "", Backups: []backupFileResponse{}})
		return
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		writeError(w, http.StatusBadRequest, "backup destination is not readable")
		return
	}
	backups := []backupFileResponse{}
	for _, entry := range entries {
		if entry.IsDir() || !backupFileNameRE.MatchString(entry.Name()) {
			continue
		}
		info, err := entry.Info()
		if err != nil {
			writeError(w, http.StatusBadRequest, "backup destination is not readable")
			return
		}
		if !info.Mode().IsRegular() {
			continue
		}
		backups = append(backups, backupFileResponse{
			Name: entry.Name(), SizeBytes: info.Size(),
			CreatedAt: info.ModTime().UTC().Format(time.RFC3339),
		})
	}
	sort.Slice(backups, func(i, j int) bool { return backups[i].Name > backups[j].Name })
	writeJSON(w, http.StatusOK, backupsResponse{Directory: dir, Backups: backups})
}

func (s *server) handleBackupRun(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	sc, err := s.store.LoadBackupSchedule(r.Context())
	if err != nil {
		s.internalError(w, "load backup schedule failed", err)
		return
	}
	dest := strings.TrimSpace(sc.Destination)
	now := s.now().UTC()
	publishPreflightFail := func(msg string) {
		s.publish("backup.failed", map[string]any{
			"status": "error", "file": sc.LastFile, "error": msg, "last_run_at": now.Format(time.RFC3339),
		})
	}
	if dest == "" {
		publishPreflightFail(ErrBackupDestinationMissing.Error())
		writeError(w, http.StatusBadRequest, ErrBackupDestinationMissing.Error())
		return
	}
	passphrase := os.Getenv(backupPassphraseEnv)
	if strings.TrimSpace(passphrase) == "" {
		publishPreflightFail(ErrBackupPassphraseMissing.Error())
		writeError(w, http.StatusBadRequest, ErrBackupPassphraseMissing.Error())
		return
	}
	result, err := RunBackup(r.Context(), s.store, s.dataDir, dest, sc.RetentionCount,
		passphrase, now, s.log, s.hub)
	switch {
	case err == nil:
		writeJSON(w, http.StatusOK, backupFileResponse{
			Name: result.Name, SizeBytes: result.SizeBytes,
			CreatedAt: result.CreatedAt.UTC().Format(time.RFC3339),
		})
	case errors.Is(err, ErrBackupAlreadyRunning):
		writeError(w, http.StatusConflict, ErrBackupAlreadyRunning.Error())
	case errors.Is(err, ErrBackupPassphraseMissing):
		writeError(w, http.StatusBadRequest, ErrBackupPassphraseMissing.Error())
	case errors.Is(err, ErrBackupDestinationMissing):
		writeError(w, http.StatusBadRequest, ErrBackupDestinationMissing.Error())
	default:
		s.log.Error("manual backup failed", "error", err)
		writeError(w, http.StatusInternalServerError, "failed to create backup")
	}
}

// RunBackup builds, encrypts and atomically writes one backup into destination,
// prunes older platform backups down to retention, and records the run outcome
// in the stored schedule state. Preflight errors (missing destination or
// passphrase) and ErrBackupAlreadyRunning leave the stored state untouched.
func RunBackup(ctx context.Context, st BackupRunStore, dataDir, destination string, retention int,
	passphrase string, now time.Time, log *slog.Logger, hubs ...*stream.Hub) (BackupRunResult, error) {
	if log == nil {
		log = slog.Default()
	}
	var hub *stream.Hub
	for _, h := range hubs {
		if h != nil {
			hub = h
			break
		}
	}
	dest := strings.TrimSpace(destination)
	if dest == "" {
		return BackupRunResult{}, ErrBackupDestinationMissing
	}
	if strings.TrimSpace(passphrase) == "" {
		return BackupRunResult{}, ErrBackupPassphraseMissing
	}
	if !backupRunMu.TryLock() {
		return BackupRunResult{}, ErrBackupAlreadyRunning
	}
	defer backupRunMu.Unlock()
	if now.IsZero() {
		now = time.Now()
	}
	now = now.UTC()
	publish := func(eventType string, data map[string]any) {
		if hub != nil {
			hub.Publish(eventType, data)
		}
	}
	fail := func(cause error) (BackupRunResult, error) {
		lastFile, msg := recordBackupFailure(ctx, st, now, cause, log)
		publish("backup.failed", map[string]any{
			"status": "error", "file": lastFile, "error": msg, "last_run_at": now.Format(time.RFC3339),
		})
		return BackupRunResult{}, cause
	}
	publish("backup.started", map[string]any{
		"status": "running", "file": "", "last_run_at": now.Format(time.RFC3339),
	})
	built, err := BuildBackupArchive(ctx, st, dataDir, log)
	if err != nil {
		return fail(fmt.Errorf("build backup archive: %w", err))
	}
	defer built.Remove()
	name := "sqlaudit-backup-" + now.Format("20060102-150405") + ".sqlbackup"
	path := filepath.Join(dest, name)
	size, err := writeBackupAtomic(dest, path, func(tmpName string) error {
		if err := backup.EncryptFile(built.Path, tmpName, passphrase); err != nil {
			return fmt.Errorf("encrypt backup: %w", err)
		}
		return nil
	})
	if err != nil {
		return fail(err)
	}
	if retention < store.MinBackupRetentionCount {
		retention = store.DefaultBackupRetentionCount
	}
	if err := pruneBackups(dest, retention); err != nil {
		log.WarnContext(ctx, "prune backups failed", "error", err)
	}
	if err := st.SaveBackupScheduleState(ctx, store.BackupRunState{
		LastRunAt: &now, LastStatus: "ok", LastError: "", LastFile: name,
	}); err != nil {
		log.ErrorContext(ctx, "record backup run state failed", "error", err)
	}
	publish("backup.finished", map[string]any{
		"status": "ok", "file": name, "last_run_at": now.Format(time.RFC3339),
	})
	return BackupRunResult{Name: name, SizeBytes: size, CreatedAt: now}, nil
}

func recordBackupFailure(ctx context.Context, st BackupRunStore, now time.Time, cause error, log *slog.Logger) (lastFile, msg string) {
	if prev, err := st.LoadBackupSchedule(ctx); err == nil {
		lastFile = prev.LastFile
	}
	msg = cause.Error()
	if r := []rune(msg); len(r) > 500 {
		msg = string(r[:500])
	}
	if err := st.SaveBackupScheduleState(ctx, store.BackupRunState{
		LastRunAt: &now, LastStatus: "error", LastError: msg, LastFile: lastFile,
	}); err != nil {
		log.ErrorContext(ctx, "record backup run failure failed", "error", err)
	}
	return lastFile, msg
}

func writeBackupAtomic(dir, path string, write func(tmpName string) error) (int64, error) {
	tmp, err := os.CreateTemp(dir, ".sqlaudit-backup-*.tmp")
	if err != nil {
		return 0, fmt.Errorf("create backup temp file: %w", err)
	}
	tmpName := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpName)
		}
	}()
	if err := tmp.Chmod(0o600); err != nil {
		_ = tmp.Close()
		return 0, fmt.Errorf("set backup file permissions: %w", err)
	}
	if err := tmp.Close(); err != nil {
		return 0, fmt.Errorf("prepare backup temp file: %w", err)
	}
	if err := write(tmpName); err != nil {
		return 0, err
	}
	synced, err := os.OpenFile(tmpName, os.O_RDWR, 0)
	if err != nil {
		return 0, fmt.Errorf("open backup file for sync: %w", err)
	}
	if err := synced.Sync(); err != nil {
		_ = synced.Close()
		return 0, fmt.Errorf("sync backup file: %w", err)
	}
	info, err := synced.Stat()
	if err != nil {
		_ = synced.Close()
		return 0, fmt.Errorf("stat backup file: %w", err)
	}
	if err := synced.Close(); err != nil {
		return 0, fmt.Errorf("close backup file: %w", err)
	}
	if err := os.Rename(tmpName, path); err != nil {
		// Windows cannot rename over an existing file; match POSIX overwrite
		// semantics for a backup created in the same UTC second.
		if _, statErr := os.Stat(path); statErr == nil {
			_ = os.Remove(path)
			err = os.Rename(tmpName, path)
		}
		if err != nil {
			return 0, fmt.Errorf("move backup file into place: %w", err)
		}
	}
	cleanup = false
	return info.Size(), nil
}

// pruneBackups keeps the newest keep platform backup files in dir and deletes
// older ones. Files not matching the platform backup name pattern are never
// touched.
func pruneBackups(dir string, keep int) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return fmt.Errorf("read backup destination: %w", err)
	}
	var names []string
	for _, entry := range entries {
		if entry.IsDir() || !backupFileNameRE.MatchString(entry.Name()) {
			continue
		}
		names = append(names, entry.Name())
	}
	sort.Sort(sort.Reverse(sort.StringSlice(names)))
	var firstErr error
	for i := keep; i < len(names); i++ {
		if err := os.Remove(filepath.Join(dir, names[i])); err != nil && !errors.Is(err, os.ErrNotExist) && firstErr == nil {
			firstErr = err
		}
	}
	return firstErr
}
