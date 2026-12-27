package update

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"reflect"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

var checkNow = time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)

// releaseServer is a fake GitHub release download endpoint.
type releaseServer struct {
	descriptor       []byte
	sig              []byte
	descriptorStatus int
	sigStatus        int
}

func newReleaseServer(t *testing.T, rs releaseServer) *httptest.Server {
	t.Helper()
	mux := http.NewServeMux()
	serve := func(body []byte, status int) http.HandlerFunc {
		return func(w http.ResponseWriter, _ *http.Request) {
			if status != 0 {
				w.WriteHeader(status)
				return
			}
			_, _ = w.Write(body)
		}
	}
	mux.HandleFunc("/latest.json", serve(rs.descriptor, rs.descriptorStatus))
	mux.HandleFunc("/latest.json.sig", serve(rs.sig, rs.sigStatus))
	srv := httptest.NewServer(mux)
	t.Cleanup(srv.Close)
	return srv
}

type signedRelease struct {
	pub        ed25519.PublicKey
	priv       ed25519.PrivateKey
	descriptor []byte
	sig        []byte
}

func newSignedRelease(t *testing.T, descriptor string) signedRelease {
	t.Helper()
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	env, err := Sign(priv, []byte(descriptor), "test-key")
	if err != nil {
		t.Fatalf("sign: %v", err)
	}
	raw, err := env.JSON()
	if err != nil {
		t.Fatalf("envelope JSON: %v", err)
	}
	return signedRelease{pub: pub, priv: priv, descriptor: []byte(descriptor), sig: raw}
}

func testChecker(srv *httptest.Server, pub ed25519.PublicKey) Checker {
	return Checker{
		URL:       srv.URL + "/latest.json",
		Client:    srv.Client(),
		PublicKey: pub,
		KeyID:     "test-key",
		Now:       func() time.Time { return checkNow },
	}
}

const validDescriptor = `{"version":"1.2.3","installer":"setup.exe","sha256":"abc","manifest":"m.json"}`

func TestCheckerValidSignedDescriptor(t *testing.T) {
	rel := newSignedRelease(t, validDescriptor)
	srv := newReleaseServer(t, releaseServer{descriptor: rel.descriptor, sig: rel.sig})
	st := testChecker(srv, rel.pub).Check(context.Background())
	if st.Err != "" {
		t.Fatalf("Check error = %q, want none", st.Err)
	}
	if st.LatestVersion != "1.2.3" {
		t.Fatalf("LatestVersion = %q, want 1.2.3", st.LatestVersion)
	}
	if st.Installer != "setup.exe" {
		t.Fatalf("Installer = %q, want setup.exe", st.Installer)
	}
	if st.InstallerSHA256 != "abc" {
		t.Fatalf("InstallerSHA256 = %q, want abc", st.InstallerSHA256)
	}
	if want := srv.URL + "/setup.exe"; st.InstallerURL != want {
		t.Fatalf("InstallerURL = %q, want %q", st.InstallerURL, want)
	}
	if !st.CheckedAt.Equal(checkNow) {
		t.Fatalf("CheckedAt = %v, want %v", st.CheckedAt, checkNow)
	}
}

func TestCheckerRejects(t *testing.T) {
	rel := newSignedRelease(t, validDescriptor)
	other := newSignedRelease(t, `{"version":"9.9.9"}`)
	otherKey, _, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate other key: %v", err)
	}

	cases := []struct {
		name   string
		server releaseServer
		pub    ed25519.PublicKey
		url    string
	}{
		{name: "bad signature", server: releaseServer{descriptor: other.descriptor, sig: rel.sig}, pub: rel.pub},
		{name: "unknown key id", server: releaseServer{descriptor: rel.descriptor, sig: mustSign(t, rel.priv, validDescriptor, "other-key")}, pub: rel.pub},
		{name: "wrong public key", server: releaseServer{descriptor: rel.descriptor, sig: rel.sig}, pub: otherKey},
		{name: "missing signature", server: releaseServer{descriptor: rel.descriptor, sigStatus: http.StatusNotFound}, pub: rel.pub},
		{name: "missing descriptor", server: releaseServer{descriptorStatus: http.StatusInternalServerError, sig: rel.sig}, pub: rel.pub},
		{name: "malformed envelope", server: releaseServer{descriptor: rel.descriptor, sig: []byte(`{`)}, pub: rel.pub},
		{name: "malformed descriptor", server: releaseServer{descriptor: []byte(`{`), sig: mustSign(t, rel.priv, `{`, "test-key")}, pub: rel.pub},
		{name: "empty version", server: releaseServer{descriptor: []byte(`{"version":""}`), sig: mustSign(t, rel.priv, `{"version":""}`, "test-key")}, pub: rel.pub},
		{name: "network error", pub: rel.pub, url: "http://127.0.0.1:1/latest.json"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			var target string
			if tc.url != "" {
				target = tc.url
			} else {
				srv := newReleaseServer(t, tc.server)
				target = srv.URL + "/latest.json"
			}
			c := Checker{
				URL: target, Client: &http.Client{Timeout: 2 * time.Second},
				PublicKey: tc.pub, KeyID: "test-key", Now: func() time.Time { return checkNow },
			}
			st := c.Check(context.Background())
			if st.Err == "" {
				t.Fatalf("Check accepted %s", tc.name)
			}
			if st.LatestVersion != "" {
				t.Fatalf("LatestVersion = %q on error, want empty", st.LatestVersion)
			}
			if !st.CheckedAt.Equal(checkNow) {
				t.Fatalf("CheckedAt = %v, want %v", st.CheckedAt, checkNow)
			}
			if env, err := ParseEnvelope(tc.server.sig); err == nil && strings.Contains(st.Err, env.Signature) {
				t.Fatalf("error leaks the signature: %q", st.Err)
			}
		})
	}
}

func mustSign(t *testing.T, priv ed25519.PrivateKey, payload, keyID string) []byte {
	t.Helper()
	env, err := Sign(priv, []byte(payload), keyID)
	if err != nil {
		t.Fatalf("sign: %v", err)
	}
	raw, err := env.JSON()
	if err != nil {
		t.Fatalf("envelope JSON: %v", err)
	}
	return raw
}

func TestCheckerVerifiesBeforeParsing(t *testing.T) {
	// The descriptor is valid JSON claiming 9.9.9, but the signature covers a
	// different document. A parser-first implementation would return 9.9.9.
	rel := newSignedRelease(t, validDescriptor)
	srv := newReleaseServer(t, releaseServer{
		descriptor: []byte(`{"version":"9.9.9"}`),
		sig:        rel.sig,
	})
	st := testChecker(srv, rel.pub).Check(context.Background())
	if st.Err == "" || st.LatestVersion != "" {
		t.Fatalf("Check = %+v, want an error and no version", st)
	}
}

func TestCacheKeepsLastStatus(t *testing.T) {
	calls := 0
	c := NewCache(func(context.Context) Status {
		calls++
		return Status{LatestVersion: "1.0.0", CheckedAt: checkNow}
	})
	if got := c.Status(); !reflect.DeepEqual(got, Status{}) {
		t.Fatalf("initial Status = %+v, want zero", got)
	}
	if got := c.Refresh(context.Background()); got.LatestVersion != "1.0.0" {
		t.Fatalf("Refresh = %+v", got)
	}
	if got := c.Status(); got.LatestVersion != "1.0.0" || !got.CheckedAt.Equal(checkNow) {
		t.Fatalf("Status = %+v", got)
	}
	if calls != 1 {
		t.Fatalf("check calls = %d, want 1", calls)
	}
}

func TestCacheFailureNeverOffersUpdate(t *testing.T) {
	fail := false
	c := NewCache(func(context.Context) Status {
		if fail {
			return Status{CheckedAt: checkNow, Err: "fetch latest.json: boom"}
		}
		return Status{LatestVersion: "1.2.3", CheckedAt: checkNow}
	})
	c.Refresh(context.Background())
	fail = true
	c.Refresh(context.Background())
	got := c.Status()
	if got.LatestVersion != "" || got.Err == "" {
		t.Fatalf("Status after failure = %+v, want no version and an error", got)
	}
}

func TestCacheConcurrentAccess(t *testing.T) {
	var seq atomic.Int64
	c := NewCache(func(context.Context) Status {
		n := seq.Add(1)
		return Status{LatestVersion: "1.0." + strings.Repeat("0", int(n%3)), CheckedAt: checkNow}
	})
	var wg sync.WaitGroup
	for i := 0; i < 20; i++ {
		wg.Add(2)
		go func() { defer wg.Done(); c.Refresh(context.Background()) }()
		go func() { defer wg.Done(); _ = c.Status() }()
	}
	wg.Wait()
	if got := c.Status(); got.CheckedAt.IsZero() {
		t.Fatalf("Status = %+v after concurrent refreshes", got)
	}
}

func TestCacheRunRefreshesOnStartupAndInterval(t *testing.T) {
	checked := make(chan struct{}, 8)
	c := NewCache(func(context.Context) Status {
		checked <- struct{}{}
		return Status{CheckedAt: checkNow}
	})
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		c.Run(ctx, 10*time.Millisecond)
	}()
	for i := 0; i < 2; i++ {
		select {
		case <-checked:
		case <-time.After(2 * time.Second):
			t.Fatalf("refresh %d did not run", i+1)
		}
	}
	cancel()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("Run did not stop after cancellation")
	}
}

func TestCheckerNoDescriptorPublished(t *testing.T) {
	rel := newSignedRelease(t, validDescriptor)
	srv := newReleaseServer(t, releaseServer{descriptorStatus: http.StatusNotFound, sig: rel.sig})
	st := testChecker(srv, rel.pub).Check(context.Background())
	if st.Err != "no update descriptor published" || st.LatestVersion != "" || st.Installer != "" || st.InstallerURL != "" {
		t.Fatalf("Check = %+v, want exactly the no-descriptor error and no offer", st)
	}
	srv = newReleaseServer(t, releaseServer{descriptorStatus: http.StatusInternalServerError, sig: rel.sig})
	st = testChecker(srv, rel.pub).Check(context.Background())
	if st.Err != "fetch latest.json: unexpected HTTP status 500" {
		t.Fatalf("500 error = %q, want it unchanged", st.Err)
	}
}

func TestCheckerParsesInstallerAndAgentSignatures(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	installerSig, err := SignArtifact(priv, "test-key", "1.2.3", 999, "installer-sha")
	if err != nil {
		t.Fatalf("sign installer: %v", err)
	}
	agentSig, err := SignArtifact(priv, "test-key", "1.2.3", 111, "agent-sha")
	if err != nil {
		t.Fatalf("sign agent: %v", err)
	}
	agentJSON, err := json.Marshal(AgentUpdateSignature{OS: "linux", Arch: "amd64", ArtifactSignature: agentSig})
	if err != nil {
		t.Fatalf("marshal agent signature: %v", err)
	}
	installerJSON, err := json.Marshal(installerSig)
	if err != nil {
		t.Fatalf("marshal installer signature: %v", err)
	}
	descriptor := `{"version":"1.2.3","installer":"setup.exe","sha256":"installer-sha","manifest":"m.json","installer_signature":` +
		string(installerJSON) + `,"agent_updates":[` + string(agentJSON) + `]}`
	env, err := Sign(priv, []byte(descriptor), "test-key")
	if err != nil {
		t.Fatalf("sign descriptor: %v", err)
	}
	rawEnv, err := env.JSON()
	if err != nil {
		t.Fatalf("envelope JSON: %v", err)
	}
	srv := newReleaseServer(t, releaseServer{descriptor: []byte(descriptor), sig: rawEnv})
	st := testChecker(srv, pub).Check(context.Background())
	if st.Err != "" {
		t.Fatalf("Check error = %q", st.Err)
	}
	if st.InstallerSignature == nil || st.InstallerSignature.Size != 999 || st.InstallerSignature.SHA256 != "installer-sha" {
		t.Fatalf("installer signature = %+v", st.InstallerSignature)
	}
	got, ok := st.AgentSignature("linux", "amd64", "1.2.3", "agent-sha", 111)
	if !ok || got.KeyID != "test-key" || got.Version != "1.2.3" {
		t.Fatalf("AgentSignature = %+v, %v", got, ok)
	}
	if _, ok := st.AgentSignature("linux", "amd64", "1.2.3", "other-sha", 111); ok {
		t.Fatal("AgentSignature matched a different sha256")
	}
}

func TestCheckerRejectsTamperedInnerSignatures(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatalf("generate key: %v", err)
	}
	installerSig, err := SignArtifact(priv, "test-key", "1.2.3", 999, "installer-sha")
	if err != nil {
		t.Fatalf("sign installer: %v", err)
	}
	good, err := json.Marshal(installerSig)
	if err != nil {
		t.Fatal(err)
	}
	badSig := installerSig
	badSig.Size = 1000
	bad, err := json.Marshal(badSig)
	if err != nil {
		t.Fatal(err)
	}
	for name, inner := range map[string]string{
		"tampered size": string(bad),
		"missing key_id": func() string {
			s := installerSig
			s.KeyID = ""
			raw, _ := json.Marshal(s)
			return string(raw)
		}(),
	} {
		t.Run(name, func(t *testing.T) {
			descriptor := `{"version":"1.2.3","installer":"setup.exe","sha256":"installer-sha","manifest":"m.json","installer_signature":` + inner + `}`
			env, err := Sign(priv, []byte(descriptor), "test-key")
			if err != nil {
				t.Fatal(err)
			}
			rawEnv, _ := env.JSON()
			srv := newReleaseServer(t, releaseServer{descriptor: []byte(descriptor), sig: rawEnv})
			st := testChecker(srv, pub).Check(context.Background())
			if st.Err == "" || st.LatestVersion != "" {
				t.Fatalf("Check accepted %s: %+v", name, st)
			}
		})
	}
	_ = good
}

func TestCheckerEnforcesSignedExpiry(t *testing.T) {
	expired := `{"version":"1.2.3","installer":"setup.exe","sha256":"abc","manifest":"m.json","expires":"2026-01-31T09:00:00Z"}`
	valid := `{"version":"1.2.3","installer":"setup.exe","sha256":"abc","manifest":"m.json","expires":"2026-02-02T09:00:00Z"}`
	malformed := `{"version":"1.2.3","installer":"setup.exe","sha256":"abc","manifest":"m.json","expires":"not-a-time"}`

	for name, tc := range map[string]struct {
		descriptor string
		wantErr    bool
	}{
		"expired refused":   {descriptor: expired, wantErr: true},
		"future accepted":   {descriptor: valid},
		"malformed refused": {descriptor: malformed, wantErr: true},
	} {
		t.Run(name, func(t *testing.T) {
			rel := newSignedRelease(t, tc.descriptor)
			srv := newReleaseServer(t, releaseServer{descriptor: rel.descriptor, sig: rel.sig})
			st := testChecker(srv, rel.pub).Check(context.Background())
			if tc.wantErr {
				if st.Err == "" || st.LatestVersion != "" {
					t.Fatalf("Check = %+v, want error and no version", st)
				}
				if name == "expired refused" && !strings.Contains(st.Err, "expired") {
					t.Fatalf("expired error = %q, want it to name the expiry", st.Err)
				}
				return
			}
			if st.Err != "" || st.LatestVersion != "1.2.3" {
				t.Fatalf("Check = %+v, want valid descriptor accepted", st)
			}
			if st.Expires != "2026-02-02T09:00:00Z" {
				t.Fatalf("Expires = %q, want the signed expiry", st.Expires)
			}
		})
	}
}

func TestCheckerPersistsNextKeyOnlyAfterValidSignatureAndAcceptsIt(t *testing.T) {
	pinnedPub, pinnedPriv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	nextPub, nextPriv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	nextKeyJSON := `"next_key":{"key_id":"next-key","public_key":"` + base64.StdEncoding.EncodeToString(nextPub) + `"}`
	installerSig, err := SignArtifact(pinnedPriv, "test-key", "1.2.3", 3, "abc")
	if err != nil {
		t.Fatal(err)
	}
	installerSigJSON, err := json.Marshal(installerSig)
	if err != nil {
		t.Fatal(err)
	}
	first := `{"version":"1.2.3","installer":"setup.exe","sha256":"abc","manifest":"m.json","expires":"2026-02-02T09:00:00Z","installer_signature":` + string(installerSigJSON) + `,` + nextKeyJSON + `}`
	second := `{"version":"1.2.4","installer":"setup.exe","sha256":"def","manifest":"m.json","expires":"2026-02-02T09:00:00Z"}`

	signWith := func(priv ed25519.PrivateKey, keyID, payload string) []byte {
		t.Helper()
		env, err := Sign(priv, []byte(payload), keyID)
		if err != nil {
			t.Fatalf("sign: %v", err)
		}
		raw, err := env.JSON()
		if err != nil {
			t.Fatalf("envelope JSON: %v", err)
		}
		return raw
	}

	dir := t.TempDir()
	tamperedPath := t.TempDir()
	// A next_key attached to a manifest with an invalid signature is ignored.
	srvBad := newReleaseServer(t, releaseServer{descriptor: []byte(first), sig: signWith(pinnedPriv, "other-key", first)})
	badChecker := Checker{URL: srvBad.URL + "/latest.json", Client: srvBad.Client(), PublicKey: pinnedPub, KeyID: "test-key", Now: func() time.Time { return checkNow }, TrustDir: tamperedPath}
	if st := badChecker.Check(context.Background()); st.Err == "" {
		t.Fatalf("tampered signature accepted: %+v", st)
	}
	if entries, _ := os.ReadDir(tamperedPath); len(entries) != 0 {
		t.Fatalf("tampered manifest persisted trust state: %v", entries)
	}

	// A valid manifest signed by the pinned key persists next_key.
	rel1 := signedRelease{pub: pinnedPub, priv: pinnedPriv, descriptor: []byte(first), sig: signWith(pinnedPriv, "test-key", first)}
	srv1 := newReleaseServer(t, releaseServer{descriptor: rel1.descriptor, sig: rel1.sig})
	c := Checker{URL: srv1.URL + "/latest.json", Client: srv1.Client(), PublicKey: pinnedPub, KeyID: "test-key", Now: func() time.Time { return checkNow }, TrustDir: dir}
	st := c.Check(context.Background())
	if st.Err != "" || st.LatestVersion != "1.2.3" {
		t.Fatalf("first Check = %+v, want accepted", st)
	}
	if st.NextKey == nil || st.NextKey.KeyID != "next-key" || st.NextKey.PublicKey != base64.StdEncoding.EncodeToString(nextPub) {
		t.Fatalf("NextKey = %+v, want signed next key", st.NextKey)
	}
	if st.InstallerSignature == nil || st.InstallerSignature.Expires != "2026-02-02T09:00:00Z" || st.InstallerSignature.NextKey == nil {
		t.Fatalf("installer descriptor missing manifest metadata: %+v", st.InstallerSignature)
	}
	entries, err := os.ReadDir(dir)
	if err != nil || len(entries) != 1 {
		t.Fatalf("trust dir entries = %v, %v; want the persisted next key", entries, err)
	}

	// A later manifest signed by the persisted next key is accepted.
	srv2 := newReleaseServer(t, releaseServer{descriptor: []byte(second), sig: signWith(nextPriv, "next-key", second)})
	c2 := Checker{URL: srv2.URL + "/latest.json", Client: srv2.Client(), PublicKey: pinnedPub, KeyID: "test-key", Now: func() time.Time { return checkNow }, TrustDir: dir}
	st2 := c2.Check(context.Background())
	if st2.Err != "" || st2.LatestVersion != "1.2.4" {
		t.Fatalf("next-key signed Check = %+v, want accepted", st2)
	}
}
