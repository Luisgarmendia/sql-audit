package update

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"
)

func sha256Of(b []byte) string {
	sum := sha256.Sum256(b)
	return hex.EncodeToString(sum[:])
}

// installerServer serves setup.exe in the descriptor's directory.
func installerServer(t *testing.T, body []byte) *httptest.Server {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/setup.exe" {
			http.NotFound(w, r)
			return
		}
		_, _ = w.Write(body)
	}))
	t.Cleanup(srv.Close)
	return srv
}

func offeredStatus(srv *httptest.Server, sha string) Status {
	return Status{
		LatestVersion:   "1.2.4",
		Installer:       "setup.exe",
		InstallerSHA256: sha,
		InstallerURL:    srv.URL + "/setup.exe",
		CheckedAt:       checkNow,
	}
}

func TestApplierStagesVerifiedInstallerAndLaunchesOnce(t *testing.T) {
	body := []byte("installer bytes")
	srv := installerServer(t, body)
	dataDir := t.TempDir()
	var launched []string
	a := &Applier{
		GOOS:    "windows",
		Status:  func() Status { return offeredStatus(srv, sha256Of(body)) },
		DataDir: dataDir,
		Client:  srv.Client(),
		Launch: func(path string) error {
			launched = append(launched, path)
			return nil
		},
	}
	staged, err := a.Stage(context.Background(), "1.2.3")
	if err != nil {
		t.Fatalf("Stage: %v", err)
	}
	if staged.TargetVersion != "1.2.4" {
		t.Fatalf("TargetVersion = %q, want 1.2.4", staged.TargetVersion)
	}
	if !strings.HasPrefix(staged.InstallerPath, dataDir) {
		t.Fatalf("installer path %q is not under the data dir %q", staged.InstallerPath, dataDir)
	}
	got, err := os.ReadFile(staged.InstallerPath)
	if err != nil {
		t.Fatalf("read staged installer: %v", err)
	}
	if !bytes.Equal(got, body) {
		t.Fatalf("staged installer = %q, want %q", got, body)
	}
	if len(launched) != 0 {
		t.Fatalf("launcher ran during Stage: %v", launched)
	}
	if err := staged.Launch(); err != nil {
		t.Fatalf("Launch: %v", err)
	}
	if len(launched) != 1 || launched[0] != staged.InstallerPath {
		t.Fatalf("launcher calls = %v, want exactly [%s]", launched, staged.InstallerPath)
	}
	// Kept in the staging directory for a manual rollback.
	if _, err := os.Stat(staged.InstallerPath); err != nil {
		t.Fatalf("staged installer was not kept: %v", err)
	}
	// A launched apply owns the host until it restarts.
	if _, err := a.Stage(context.Background(), "1.2.3"); !errors.Is(err, errApplyInProgress) {
		t.Fatalf("second Stage = %v, want errApplyInProgress", err)
	}
}

func TestApplierRejectsInstallerSHA256Mismatch(t *testing.T) {
	served := []byte("tampered installer")
	srv := installerServer(t, served)
	dataDir := t.TempDir()
	launched := 0
	a := &Applier{
		GOOS:    "windows",
		Status:  func() Status { return offeredStatus(srv, sha256Of([]byte("expected installer"))) },
		DataDir: dataDir,
		Client:  srv.Client(),
		Launch: func(string) error {
			launched++
			return nil
		},
	}
	if _, err := a.Stage(context.Background(), "1.2.3"); err == nil {
		t.Fatal("Stage accepted an installer whose sha256 differs from the descriptor")
	}
	if launched != 0 {
		t.Fatalf("launcher ran %d times after a sha256 mismatch", launched)
	}
	entries, err := os.ReadDir(dataDir)
	if err != nil {
		t.Fatalf("read data dir: %v", err)
	}
	if len(entries) != 0 {
		t.Fatalf("staging directory was not removed: %v", entries)
	}
	// The rejected apply releases the host, so a correct descriptor can retry.
	a.Status = func() Status { return offeredStatus(srv, sha256Of(served)) }
	if _, err := a.Stage(context.Background(), "1.2.3"); err != nil {
		t.Fatalf("Stage after a rejected apply: %v", err)
	}
}

func TestApplierRejectsStatusWithoutOfferedUpdate(t *testing.T) {
	srv := installerServer(t, []byte("installer"))
	sha := sha256Of([]byte("installer"))
	base := offeredStatus(srv, sha)
	with := func(change func(*Status)) Status {
		st := base
		change(&st)
		return st
	}
	cases := []struct {
		name   string
		status Status
	}{
		{"never checked", Status{}},
		{"check error", with(func(st *Status) { st.Err = "update verify: bad signature" })},
		{"equal version", with(func(st *Status) { st.LatestVersion = "1.2.3" })},
		{"older version", with(func(st *Status) { st.LatestVersion = "1.2.2" })},
		{"dev latest", with(func(st *Status) { st.LatestVersion = "dev" })},
		{"dev current", with(func(st *Status) { st.LatestVersion = "dev" })},
		{"empty installer", with(func(st *Status) { st.Installer = "" })},
		{"installer is a path", with(func(st *Status) { st.Installer = "../setup.exe" })},
		{"installer has a separator", with(func(st *Status) { st.Installer = `dir\\setup.exe` })},
		{"empty url", with(func(st *Status) { st.InstallerURL = "" })},
		{"empty sha", with(func(st *Status) { st.InstallerSHA256 = "" })},
		{"short sha", with(func(st *Status) { st.InstallerSHA256 = "abc" })},
		{"non-hex sha", with(func(st *Status) { st.InstallerSHA256 = strings.Repeat("z", 64) })},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			current := "1.2.3"
			if tc.name == "dev current" {
				current = "dev"
			}
			launched := 0
			a := &Applier{
				GOOS:    "windows",
				Status:  func() Status { return tc.status },
				DataDir: t.TempDir(),
				Client:  srv.Client(),
				Launch: func(string) error {
					launched++
					return nil
				},
			}
			if _, err := a.Stage(context.Background(), current); !errors.Is(err, errNoUpdate) {
				t.Fatalf("Stage = %v, want errNoUpdate", err)
			}
			if launched != 0 {
				t.Fatalf("launcher ran %d times without an offered update", launched)
			}
		})
	}
}

func TestApplierAllowsOnlyOneApply(t *testing.T) {
	body := []byte("installer")
	srv := installerServer(t, body)
	a := &Applier{
		GOOS:    "windows",
		Status:  func() Status { return offeredStatus(srv, sha256Of(body)) },
		DataDir: t.TempDir(),
		Client:  srv.Client(),
		Launch:  func(string) error { return nil },
	}
	first, err := a.Stage(context.Background(), "1.2.3")
	if err != nil {
		t.Fatalf("first Stage: %v", err)
	}
	if _, err := a.Stage(context.Background(), "1.2.3"); !errors.Is(err, errApplyInProgress) {
		t.Fatalf("concurrent Stage = %v, want errApplyInProgress", err)
	}
	if err := first.Launch(); err != nil {
		t.Fatalf("Launch: %v", err)
	}
}

func TestApplierLaunchFailureCanRetry(t *testing.T) {
	body := []byte("installer")
	srv := installerServer(t, body)
	fail := true
	a := &Applier{
		GOOS:    "windows",
		Status:  func() Status { return offeredStatus(srv, sha256Of(body)) },
		DataDir: t.TempDir(),
		Client:  srv.Client(),
		Launch: func(string) error {
			if fail {
				return errors.New("cannot start installer")
			}
			return nil
		},
	}
	staged, err := a.Stage(context.Background(), "1.2.3")
	if err != nil {
		t.Fatalf("Stage: %v", err)
	}
	if err := staged.Launch(); err == nil {
		t.Fatal("Launch accepted a failing launcher")
	}
	fail = false
	if _, err := a.Stage(context.Background(), "1.2.3"); err != nil {
		t.Fatalf("Stage after a failed launch: %v", err)
	}
}

// stallServer sends a first chunk, then stops sending until released.
func stallServer(t *testing.T, trickle bool) *httptest.Server {
	t.Helper()
	done := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte("part"))
		w.(http.Flusher).Flush()
		for {
			select {
			case <-done:
				return
			case <-r.Context().Done():
				return
			case <-time.After(20 * time.Millisecond):
				if trickle {
					_, _ = w.Write([]byte("x"))
					w.(http.Flusher).Flush()
				}
			}
		}
	}))
	t.Cleanup(func() { close(done); srv.Close() })
	return srv
}

func TestApplierBoundsInstallerDownload(t *testing.T) {
	cases := []struct {
		name    string
		trickle bool
		stall   time.Duration
		total   time.Duration
		want    string
	}{
		{"no progress", false, 150 * time.Millisecond, time.Minute, "no download progress for 150ms"},
		{"total limit", true, time.Minute, 300 * time.Millisecond, "download exceeded the 300ms total limit"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			srv := stallServer(t, tc.trickle)
			dataDir := t.TempDir()
			a := &Applier{
				GOOS:         "windows",
				Status:       func() Status { return offeredStatus(srv, sha256Of([]byte("x"))) },
				DataDir:      dataDir,
				Client:       srv.Client(),
				StallTimeout: tc.stall,
				TotalTimeout: tc.total,
			}
			start := time.Now()
			_, err := a.Stage(context.Background(), "1.2.3")
			if err == nil || !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("Stage error = %v, want it to contain %q", err, tc.want)
			}
			if time.Since(start) > 5*time.Second {
				t.Fatalf("Stage took %s", time.Since(start))
			}
			if entries, _ := os.ReadDir(dataDir); len(entries) != 0 {
				t.Fatalf("staging directory was not removed: %v", entries)
			}
			// The lock is released: the next Stage proceeds (fails on the bound again,
			// not with errApplyInProgress).
			if _, err := a.Stage(context.Background(), "1.2.3"); errors.Is(err, errApplyInProgress) || err == nil {
				t.Fatalf("second Stage = %v, want a download failure", err)
			}
		})
	}
}
