package update

import (
	"context"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const controldTarName = "sqlaudit-controld-1.2.4-linux-amd64.tar.gz"

func assetsDescriptor(controldSHA string) string {
	return `{"version":"1.2.4","installer":"sqlaudit-platform-setup-1.2.4.exe","sha256":"abc","manifest":"m.json","assets":[` +
		`{"os":"windows","arch":"amd64","kind":"platform-installer","name":"sqlaudit-platform-setup-1.2.4.exe","sha256":"` + strings.Repeat("f", 64) + `"},` +
		`{"os":"linux","arch":"amd64","kind":"agent","name":"sqlaudit-agent-1.2.4-linux-amd64.tar.gz","sha256":"` + strings.Repeat("a", 64) + `"},` +
		`{"os":"linux","arch":"amd64","kind":"controld","name":"` + controldTarName + `","sha256":"` + controldSHA + `"},` +
		`{"os":"linux","arch":"arm64","kind":"controld","name":"../evil.tar.gz","sha256":"` + strings.Repeat("b", 64) + `"},` +
		`{"os":"linux","arch":"amd64","kind":"future-kind","name":"x.tar.gz","sha256":"` + strings.Repeat("c", 64) + `"}]}`
}

func TestCheckerReadsAssetsAndSignatureStillCoversThem(t *testing.T) {
	sha := strings.Repeat("d", 64)
	rel := newSignedRelease(t, assetsDescriptor(sha))
	srv := newReleaseServer(t, releaseServer{descriptor: rel.descriptor, sig: rel.sig})
	st := testChecker(srv, rel.pub).Check(context.Background())
	if st.Err != "" {
		t.Fatalf("Check error = %q", st.Err)
	}
	// Legacy fields are untouched.
	if st.LatestVersion != "1.2.4" || st.InstallerSHA256 != "abc" || st.Installer != "sqlaudit-platform-setup-1.2.4.exe" {
		t.Fatalf("legacy fields = %+v", st)
	}
	// Bad entries (path in name, unknown kind) are dropped, the rest kept.
	if len(st.Assets) != 3 {
		t.Fatalf("assets = %+v, want 3 valid entries", st.Assets)
	}
	a, ok := st.HostAsset("linux", "amd64")
	if !ok || a.Name != controldTarName || a.SHA256 != sha || a.URL != srv.URL+"/"+controldTarName {
		t.Fatalf("HostAsset(linux, amd64) = %+v, %v", a, ok)
	}
	if _, ok := st.HostAsset("linux", "arm64"); ok {
		t.Fatal("linux/arm64 matched an asset that was dropped")
	}
	if w, ok := st.HostAsset("windows", "amd64"); !ok || w.Kind != "platform-installer" {
		t.Fatalf("HostAsset(windows, amd64) = %+v, %v", w, ok)
	}

	// Tampering with the assets after signing is rejected before parsing.
	tampered := strings.Replace(assetsDescriptor(sha), strings.Repeat("d", 64), strings.Repeat("e", 64), 1)
	srv2 := newReleaseServer(t, releaseServer{descriptor: []byte(tampered), sig: rel.sig})
	if st := testChecker(srv2, rel.pub).Check(context.Background()); st.Err == "" || st.LatestVersion != "" || len(st.Assets) != 0 {
		t.Fatalf("tampered descriptor accepted: %+v", st)
	}
}

func TestDescriptorWithoutAssetsKeepsWorking(t *testing.T) {
	rel := newSignedRelease(t, validDescriptor)
	srv := newReleaseServer(t, releaseServer{descriptor: rel.descriptor, sig: rel.sig})
	st := testChecker(srv, rel.pub).Check(context.Background())
	if st.Err != "" || st.LatestVersion != "1.2.3" || len(st.Assets) != 0 {
		t.Fatalf("status = %+v", st)
	}
	if !st.OffersHost("linux", "amd64") || !st.OffersHost("windows", "amd64") {
		t.Fatal("a legacy descriptor must keep offering the update")
	}
}

func TestOffersHostRequiresAnAssetOffWindows(t *testing.T) {
	st := Status{LatestVersion: "1.2.4", Assets: []Asset{{OS: "linux", Arch: "amd64", Kind: KindControld}}}
	for _, tc := range []struct {
		os, arch string
		want     bool
	}{{"linux", "amd64", true}, {"linux", "arm64", false}, {"darwin", "arm64", false}, {"windows", "amd64", true}} {
		if got := st.OffersHost(tc.os, tc.arch); got != tc.want {
			t.Errorf("OffersHost(%s, %s) = %v, want %v", tc.os, tc.arch, got, tc.want)
		}
	}
}

func linuxStatus(srv *httptest.Server, sha string) Status {
	return Status{
		LatestVersion: "1.2.4",
		Installer:     "sqlaudit-platform-setup-1.2.4.exe",
		Assets: []Asset{{
			OS: "linux", Arch: "amd64", Kind: KindControld, Name: controldTarName, SHA256: sha,
			URL: srv.URL + "/" + controldTarName,
		}},
		CheckedAt: checkNow,
	}
}

func tarballServer(t *testing.T, body []byte) *httptest.Server {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/"+controldTarName {
			http.NotFound(w, r)
			return
		}
		_, _ = w.Write(body)
	}))
	t.Cleanup(srv.Close)
	return srv
}

func TestApplierStagesTheControldTarballOnLinuxAndNeverLaunches(t *testing.T) {
	body := []byte("controld tarball")
	srv := tarballServer(t, body)
	dataDir := t.TempDir()
	launched := false
	a := &Applier{
		Status:  func() Status { return linuxStatus(srv, sha256Of(body)) },
		DataDir: dataDir,
		Client:  srv.Client(),
		GOOS:    "linux",
		GOARCH:  "amd64",
		Launch:  func(string) error { launched = true; return nil },
	}
	staged, err := a.Stage(context.Background(), "1.2.3")
	if err != nil {
		t.Fatalf("Stage: %v", err)
	}
	if !staged.Manual || staged.TargetVersion != "1.2.4" {
		t.Fatalf("staged = %+v, want a manual 1.2.4 stage", staged)
	}
	if filepath.Base(staged.InstallerPath) != controldTarName || !strings.HasPrefix(staged.InstallerPath, dataDir) {
		t.Fatalf("staged path = %q", staged.InstallerPath)
	}
	if got, err := os.ReadFile(staged.InstallerPath); err != nil || string(got) != string(body) {
		t.Fatalf("staged bytes = %q, %v", got, err)
	}
	if launched {
		t.Fatal("a Linux stage must never launch anything")
	}
	// Manual stages do not own the host: a second stage is allowed.
	if _, err := a.Stage(context.Background(), "1.2.3"); err != nil {
		t.Fatalf("second Stage: %v", err)
	}
}

func TestApplierLinuxRejectsShaMismatchAndMissingAsset(t *testing.T) {
	body := []byte("controld tarball")
	srv := tarballServer(t, body)
	dataDir := t.TempDir()
	a := &Applier{
		Status:  func() Status { return linuxStatus(srv, strings.Repeat("0", 64)) },
		DataDir: dataDir,
		Client:  srv.Client(),
		GOOS:    "linux",
		GOARCH:  "amd64",
	}
	if _, err := a.Stage(context.Background(), "1.2.3"); err == nil || !strings.Contains(err.Error(), "does not match the signed descriptor") {
		t.Fatalf("sha mismatch err = %v", err)
	}
	if entries, _ := os.ReadDir(dataDir); len(entries) != 0 {
		t.Fatalf("staging left %d entries behind", len(entries))
	}
	// No asset for this arch (and the legacy .exe must never be staged on Linux).
	a.GOARCH = "arm64"
	if _, err := a.Stage(context.Background(), "1.2.3"); err == nil {
		t.Fatal("staged without an asset for linux/arm64")
	}
}
