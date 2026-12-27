package main

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/update"
)

const (
	updateTrustHelperEnv     = "CONTROLD_UPDATE_TRUST_HELPER"
	updateTrustHelperDataDir = "CONTROLD_UPDATE_TRUST_HELPER_DATA_DIR"
	updateTrustHelperURL     = "CONTROLD_UPDATE_TRUST_HELPER_URL"
	updateTrustHelperPublic  = "CONTROLD_UPDATE_TRUST_HELPER_PUBLIC_KEY"
	updateTrustHelperWantVer = "CONTROLD_UPDATE_TRUST_HELPER_WANT_VERSION"
	updateTrustHelperKeyID   = "CONTROLD_UPDATE_TRUST_HELPER_KEY_ID"
)

func signRelease(t *testing.T, priv ed25519.PrivateKey, keyID, descriptor string) []byte {
	t.Helper()
	env, err := update.Sign(priv, []byte(descriptor), keyID)
	if err != nil {
		t.Fatalf("sign release: %v", err)
	}
	raw, err := env.JSON()
	if err != nil {
		t.Fatalf("envelope JSON: %v", err)
	}
	return raw
}

func serveRelease(t *testing.T, descriptor, sig []byte) *httptest.Server {
	t.Helper()
	mux := http.NewServeMux()
	mux.HandleFunc("/latest.json", func(w http.ResponseWriter, _ *http.Request) { _, _ = w.Write(descriptor) })
	mux.HandleFunc("/latest.json.sig", func(w http.ResponseWriter, _ *http.Request) { _, _ = w.Write(sig) })
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)
	return srv
}

func TestUpdateCheckerTrustDirPersistsAcrossRestart(t *testing.T) {
	dataDir := t.TempDir()
	checker := newUpdateChecker(dataDir)
	if want := filepath.Join(dataDir, "update-trust"); checker.TrustDir != want {
		t.Fatalf("TrustDir = %q, want %q under the data directory", checker.TrustDir, want)
	}
	if _, err := os.Stat(checker.TrustDir); !os.IsNotExist(err) {
		t.Fatalf("trust dir exists before any check (%v); want it created on demand", err)
	}

	pinnedPub, pinnedPriv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	nextPub, nextPriv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	nextKeyJSON := fmt.Sprintf(`"next_key":{"key_id":"next-key","public_key":"%s"}`,
		base64.StdEncoding.EncodeToString(nextPub))
	firstDescriptor := `{"version":"1.2.3","installer":"setup.exe","sha256":"abc","manifest":"m.json","expires":"2026-02-02T09:00:00Z",` + nextKeyJSON + `}`
	firstSrv := serveRelease(t, []byte(firstDescriptor), signRelease(t, pinnedPriv, "test-key", firstDescriptor))

	checker.URL = firstSrv.URL + "/latest.json"
	checker.Client = firstSrv.Client()
	checker.PublicKey = pinnedPub
	checker.KeyID = "test-key"
	checker.Now = func() time.Time { return time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC) }
	st := checker.Check(context.Background())
	if st.Err != "" || st.LatestVersion != "1.2.3" {
		t.Fatalf("first Check = %+v, want the rotation release accepted", st)
	}
	trustFile := filepath.Join(checker.TrustDir, "next-key.json")
	info, err := os.Stat(trustFile)
	if err != nil {
		t.Fatalf("persisted next key: %v", err)
	}
	if runtime.GOOS != "windows" && info.Mode().Perm() != 0o600 {
		t.Fatalf("next-key.json mode = %o, want 600", info.Mode().Perm())
	}

	// A second process simulates a controld restart: its in-memory trust map is
	// empty, so accepting a manifest signed by the rotated key proves the key
	// was loaded from the trust directory on disk.
	secondDescriptor := `{"version":"1.2.4","installer":"setup.exe","sha256":"def","manifest":"m.json","expires":"2026-02-02T09:00:00Z"}`
	secondSrv := serveRelease(t, []byte(secondDescriptor), signRelease(t, nextPriv, "next-key", secondDescriptor))

	cmd := exec.Command(os.Args[0], "-test.run=^TestUpdateCheckerTrustDirPersistsAcrossRestartHelper$", "-test.count=1")
	cmd.Env = append(os.Environ(),
		updateTrustHelperEnv+"=1",
		updateTrustHelperDataDir+"="+dataDir,
		updateTrustHelperURL+"="+secondSrv.URL+"/latest.json",
		updateTrustHelperPublic+"="+base64.StdEncoding.EncodeToString(pinnedPub),
		updateTrustHelperWantVer+"=1.2.4",
		updateTrustHelperKeyID+"=test-key",
	)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("checker restart subprocess failed: %v\n%s", err, out)
	}
}

func TestUpdateCheckerTrustDirPersistsAcrossRestartHelper(t *testing.T) {
	if os.Getenv(updateTrustHelperEnv) != "1" {
		t.Skip("helper for TestUpdateCheckerTrustDirPersistsAcrossRestart")
	}
	pub, err := base64.StdEncoding.DecodeString(os.Getenv(updateTrustHelperPublic))
	if err != nil {
		t.Fatalf("decode public key: %v", err)
	}
	dataDir := os.Getenv(updateTrustHelperDataDir)
	c := newUpdateChecker(dataDir)
	if want := filepath.Join(dataDir, "update-trust"); c.TrustDir != want {
		t.Fatalf("TrustDir = %q, want %q", c.TrustDir, want)
	}
	c.URL = os.Getenv(updateTrustHelperURL)
	c.PublicKey = ed25519.PublicKey(pub)
	c.KeyID = os.Getenv(updateTrustHelperKeyID)
	c.Now = func() time.Time { return time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC) }
	st := c.Check(context.Background())
	if st.Err != "" || st.LatestVersion != os.Getenv(updateTrustHelperWantVer) {
		t.Fatalf("Check after restart = %+v, want version %s accepted via the persisted next key", st, os.Getenv(updateTrustHelperWantVer))
	}
}
