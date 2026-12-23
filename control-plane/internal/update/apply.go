package update

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"runtime"
	"strings"
	"sync/atomic"
	"time"

	"github.com/sqlaudit/control-plane/internal/version"
)

var (
	// errNoUpdate means the cached status does not offer a strictly newer
	// release with a complete, verified installer description.
	errNoUpdate = errors.New("no update available")
	// errApplyInProgress means another apply already owns the host update.
	errApplyInProgress = errors.New("an update apply is already in progress")
)

// Installer download bounds: no progress for defaultStallTimeout, or more than
// defaultTotalTimeout in total, fails the apply.
const (
	defaultStallTimeout = 60 * time.Second
	defaultTotalTimeout = 10 * time.Minute
)

// stagingDirPrefix names the staging directories under the host data
// directory. A successfully staged installer is kept there for a manual
// rollback.
const stagingDirPrefix = "update-staging-"

// Applier stages and launches the host update offered by the cached status.
// The zero value is usable once Status and DataDir are set.
type Applier struct {
	// Status returns the cached update status (update.Cache.Status).
	Status func() Status
	// DataDir is the host data directory; staging happens under it.
	DataDir string
	// Client fetches the installer; nil uses http.DefaultClient.
	Client *http.Client
	// Launch starts the staged installer detached; nil uses the platform
	// launcher (on Windows: the installer with /quiet).
	Launch func(installerPath string) error
	// GOOS and GOARCH name the host being updated; empty uses the running
	// platform. Windows applies the platform installer; any other OS stages the
	// verified controld tarball for a manual apply.
	GOOS, GOARCH string
	// StallTimeout and TotalTimeout bound the installer download; zero uses
	// 60 seconds without progress and 10 minutes in total.
	StallTimeout time.Duration
	TotalTimeout time.Duration

	applying atomic.Bool
}

// Staged is a downloaded installer whose sha256 matched the verified
// descriptor. Launch it only after the HTTP response was written: the
// installer stops controld.
type Staged struct {
	TargetVersion string
	// InstallerPath is the verified file: the installer on Windows, the controld
	// tarball elsewhere.
	InstallerPath string
	// Manual means nothing is launched: the operator applies the staged tarball
	// (docs/operations/controld-on-linux.md).
	Manual bool

	owner  *Applier
	launch func(string) error
}

// Stage downloads and verifies the installer for current. It fails with
// errNoUpdate when the cached status does not offer a strictly newer release
// with a valid installer, and with errApplyInProgress while another apply owns
// the host. After a successful stage the apply stays owned: the host is about
// to restart.
func (a *Applier) Stage(ctx context.Context, current string) (*Staged, error) {
	if !a.applying.CompareAndSwap(false, true) {
		return nil, errApplyInProgress
	}
	release := true
	defer func() {
		if release {
			a.applying.Store(false)
		}
	}()

	st, ok := a.offered(current)
	if !ok {
		return nil, errNoUpdate
	}
	installerPath, err := a.download(ctx, st)
	if err != nil {
		return nil, err
	}
	if goos, _ := a.Platform(); goos != "windows" {
		// Nothing restarts the host, so the apply is not held.
		return &Staged{TargetVersion: st.LatestVersion, InstallerPath: installerPath, Manual: true, owner: a}, nil
	}
	launch := a.Launch
	if launch == nil {
		launch = launchInstaller
	}
	release = false
	return &Staged{TargetVersion: st.LatestVersion, InstallerPath: installerPath, owner: a, launch: launch}, nil
}

// Launch starts the staged installer. A launch error releases the apply so it
// can be retried; otherwise the apply stays owned because the host restarts.
func (s *Staged) Launch() error {
	if s.Manual {
		return errors.New("update apply: a staged tarball is applied manually")
	}
	if err := s.launch(s.InstallerPath); err != nil {
		s.owner.applying.Store(false)
		return err
	}
	return nil
}

// Platform returns the OS and architecture of the host being updated. It is
// safe on a nil Applier.
func (a *Applier) Platform() (goos, goarch string) {
	goos, goarch = runtime.GOOS, runtime.GOARCH
	if a != nil && a.GOOS != "" {
		goos = a.GOOS
	}
	if a != nil && a.GOARCH != "" {
		goarch = a.GOARCH
	}
	return goos, goarch
}

// offered is the cached status when it describes an update that may be
// applied: no check error, strictly newer, and a plain installer name, URL and
// sha256. Off Windows the installer fields are replaced by the host's controld
// tarball asset; the legacy .exe is never staged there.
func (a *Applier) offered(current string) (Status, bool) {
	if a.Status == nil {
		return Status{}, false
	}
	st := a.Status()
	if st.Err != "" || !version.StrictlyNewer(st.LatestVersion, current) {
		return Status{}, false
	}
	if goos, goarch := a.Platform(); goos != "windows" {
		asset, ok := st.HostAsset(goos, goarch)
		if !ok || asset.URL == "" {
			return Status{}, false
		}
		st.Installer, st.InstallerURL, st.InstallerSHA256 = asset.Name, asset.URL, asset.SHA256
	}
	name := strings.TrimSpace(st.Installer)
	if name == "" || name == "." || name == ".." || path.Base(name) != name || strings.ContainsAny(name, `/\`) {
		return Status{}, false
	}
	if strings.TrimSpace(st.InstallerURL) == "" {
		return Status{}, false
	}
	sum, err := hex.DecodeString(strings.TrimSpace(st.InstallerSHA256))
	if err != nil || len(sum) != sha256.Size {
		return Status{}, false
	}
	return st, true
}

// download fetches the installer into a fresh private staging directory and
// verifies its sha256 against the signed descriptor. The directory is removed
// on failure and kept on success.
func (a *Applier) download(ctx context.Context, st Status) (string, error) {
	dataDir := strings.TrimSpace(a.DataDir)
	if dataDir == "" {
		return "", errors.New("update apply: data directory is not configured")
	}
	stage, err := os.MkdirTemp(dataDir, stagingDirPrefix)
	if err != nil {
		return "", fmt.Errorf("update apply: create staging directory: %w", err)
	}
	if err := os.Chmod(stage, 0o700); err != nil {
		_ = os.RemoveAll(stage)
		return "", fmt.Errorf("update apply: secure staging directory: %w", err)
	}
	dest := filepath.Join(stage, st.Installer)
	if err := a.fetchBounded(ctx, st.InstallerURL, dest, st.InstallerSHA256); err != nil {
		_ = os.RemoveAll(stage)
		return "", err
	}
	return dest, nil
}

// fetchBounded runs fetchInstaller under the total and no-progress bounds and
// reports the bound that was hit as the cause.
func (a *Applier) fetchBounded(ctx context.Context, source, dest, wantSHA256 string) error {
	stall, total := a.StallTimeout, a.TotalTimeout
	if stall <= 0 {
		stall = defaultStallTimeout
	}
	if total <= 0 {
		total = defaultTotalTimeout
	}
	ctx, cancel := context.WithTimeoutCause(ctx, total,
		fmt.Errorf("download exceeded the %s total limit", total))
	defer cancel()
	ctx, cancelCause := context.WithCancelCause(ctx)
	defer cancelCause(nil)
	timer := time.AfterFunc(stall, func() {
		cancelCause(fmt.Errorf("no download progress for %s", stall))
	})
	defer timer.Stop()
	err := fetchInstaller(ctx, a.Client, source, dest, wantSHA256, func() { timer.Reset(stall) })
	if err != nil && ctx.Err() != nil {
		return fmt.Errorf("update apply: download installer: %w", context.Cause(ctx))
	}
	return err
}

// progressWriter calls progress after every write.
type progressWriter struct{ progress func() }

func (p progressWriter) Write(b []byte) (int, error) {
	p.progress()
	return len(b), nil
}

func fetchInstaller(ctx context.Context, client *http.Client, source, dest, wantSHA256 string, progress func()) error {
	if client == nil {
		client = http.DefaultClient
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, source, nil)
	if err != nil {
		return fmt.Errorf("update apply: fetch installer: %w", err)
	}
	resp, err := client.Do(req)
	if err != nil {
		return fmt.Errorf("update apply: fetch installer: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("update apply: fetch installer: unexpected HTTP status %d", resp.StatusCode)
	}
	f, err := os.OpenFile(dest, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return fmt.Errorf("update apply: create %s: %w", filepath.Base(dest), err)
	}
	h := sha256.New()
	_, copyErr := io.Copy(io.MultiWriter(f, h, progressWriter{progress}), resp.Body)
	closeErr := f.Close()
	if copyErr != nil {
		return fmt.Errorf("update apply: download installer: %w", copyErr)
	}
	if closeErr != nil {
		return fmt.Errorf("update apply: write installer: %w", closeErr)
	}
	got := hex.EncodeToString(h.Sum(nil))
	if !strings.EqualFold(got, strings.TrimSpace(wantSHA256)) {
		return fmt.Errorf("update apply: installer sha256 %s does not match the signed descriptor", got)
	}
	return nil
}
