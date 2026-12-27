package update

import (
	"context"
	"crypto/ed25519"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"path"
	"strings"
	"time"
)

// DefaultDescriptorURL is where the release workflow publishes the signed
// update descriptor; latest.json.sig is fetched from the same URL plus ".sig".
const DefaultDescriptorURL = "https://github.com/Luisgarmendia/sql-audit/releases/latest/download/latest.json"

// ErrNoDescriptor is the status error when the latest release publishes no
// latest.json (the descriptor URL answers 404).
const ErrNoDescriptor = "no update descriptor published"

var errNotFound = errors.New("unexpected HTTP status 404")

const (
	defaultHTTPTimeout = 15 * time.Second
	maxDescriptorBytes = 1 << 20
)

// Descriptor is latest.json. Its signature covers the exact bytes it was
// parsed from.
type Descriptor struct {
	Version   string `json:"version"`
	Installer string `json:"installer"`
	SHA256    string `json:"sha256"`
	Manifest  string `json:"manifest"`
	// Assets is additive (absent in releases before multi-platform).
	Assets []Asset `json:"assets,omitempty"`
	// Notes is additive too, decoded apart so bad notes never fail the check.
	Notes json.RawMessage `json:"notes,omitempty"`
	// InstallerSignature and AgentUpdates are signed release artifacts
	// published with the descriptor (additive).
	InstallerSignature *ArtifactSignature     `json:"installer_signature,omitempty"`
	AgentUpdates       []AgentUpdateSignature `json:"agent_updates,omitempty"`
	// Expires is the RFC3339 UTC expiry of the signed manifest and NextKey is
	// an optional signed next signing key.
	Expires string   `json:"expires,omitempty"`
	NextKey *NextKey `json:"next_key,omitempty"`
}

// AgentUpdateSignature is one signed agent binary descriptor in latest.json.
type AgentUpdateSignature struct {
	OS   string `json:"os"`
	Arch string `json:"arch"`
	ArtifactSignature
}

// Status is the outcome of one update check. LatestVersion and the installer
// fields are set only when the descriptor was verified and parsed; Err is a
// short reason otherwise. Only LatestVersion is served by the API: the
// installer name, hash and URL stay internal to the apply path.
type Status struct {
	LatestVersion   string
	Installer       string
	InstallerSHA256 string
	InstallerURL    string
	// Assets are the valid per-OS/arch files of the release, with URLs.
	Assets []Asset
	// Notes are the release notes of the recent versions, newest first.
	Notes []Release
	// InstallerSignature is the signed platform installer descriptor, absent
	// on pre-signing releases. AgentSignatures list the signed agent binaries
	// per platform.
	InstallerSignature *ArtifactSignature
	AgentSignatures    []AgentUpdateSignature
	Expires            string
	NextKey            *NextKey
	CheckedAt          time.Time
	Err                string
}

// Checker fetches latest.json and latest.json.sig, verifies the signature
// against PublicKey and only then parses the descriptor. The zero value uses
// the published descriptor URL, the embedded release key and a default client.
type Checker struct {
	URL       string
	Client    *http.Client
	PublicKey ed25519.PublicKey
	KeyID     string
	Now       func() time.Time
	// TrustDir, when set, stores the accepted next_key so later manifests
	// signed by that key are trusted across checks and restarts.
	TrustDir string
}

// Check runs one update check. Any fetch, signature or parse error returns a
// Status with an empty LatestVersion, so it can never offer an update.
func (c Checker) Check(ctx context.Context) Status {
	now := c.now()
	fail := func(err error) Status { return Status{CheckedAt: now, Err: err.Error()} }

	url := c.URL
	if url == "" {
		url = DefaultDescriptorURL
	}
	client := c.Client
	if client == nil {
		client = &http.Client{Timeout: defaultHTTPTimeout}
	}
	pub := c.PublicKey
	if pub == nil {
		var err error
		pub, err = ReleasePublicKey()
		if err != nil {
			return fail(fmt.Errorf("release key: %w", err))
		}
	}
	keyID := c.KeyID
	if keyID == "" {
		keyID = ReleaseKeyID
	}
	keys := trustedKeys(pub, keyID, c.TrustDir)

	payload, err := fetch(ctx, client, url)
	if errors.Is(err, errNotFound) {
		return Status{CheckedAt: now, Err: ErrNoDescriptor}
	}
	if err != nil {
		return fail(fmt.Errorf("fetch latest.json: %w", err))
	}
	sig, err := fetch(ctx, client, url+".sig")
	if err != nil {
		return fail(fmt.Errorf("fetch latest.json.sig: %w", err))
	}
	env, err := ParseEnvelope(sig)
	if err != nil {
		return fail(fmt.Errorf("parse latest.json.sig: %w", err))
	}
	// Verify before parsing: nothing in the descriptor is trusted earlier.
	if err := verifyEnvelopeWithKeys(keys, payload, env); err != nil {
		return fail(err)
	}
	var d Descriptor
	if err := json.Unmarshal(payload, &d); err != nil {
		return fail(fmt.Errorf("parse latest.json: %w", err))
	}
	d.Version = strings.TrimSpace(d.Version)
	if d.Version == "" {
		return fail(errors.New("latest.json: version is empty"))
	}
	if err := ValidateExpiry(d.Expires, now); err != nil {
		return fail(err)
	}
	if d.NextKey != nil {
		if err := d.NextKey.Validate(); err != nil {
			return fail(fmt.Errorf("latest.json: %w", err))
		}
	}
	var installerSig *ArtifactSignature
	if d.InstallerSignature != nil {
		sig := *d.InstallerSignature
		sig.Version = strings.TrimSpace(sig.Version)
		sig.SHA256 = strings.ToLower(strings.TrimSpace(sig.SHA256))
		if sig.Version != d.Version {
			return fail(fmt.Errorf("latest.json: installer signature version %q does not match %q", sig.Version, d.Version))
		}
		if sig.SHA256 != strings.ToLower(strings.TrimSpace(d.SHA256)) {
			return fail(errors.New("latest.json: installer signature sha256 does not match the descriptor"))
		}
		if err := verifyArtifactWithKeys(sig, keys); err != nil {
			return fail(fmt.Errorf("latest.json: installer signature: %w", err))
		}
		sig.Expires = d.Expires
		sig.NextKey = cloneNextKey(d.NextKey)
		installerSig = &sig
	}
	var agentSigs []AgentUpdateSignature
	for _, a := range d.AgentUpdates {
		a.OS = strings.TrimSpace(a.OS)
		a.Arch = strings.TrimSpace(a.Arch)
		a.Version = strings.TrimSpace(a.Version)
		a.SHA256 = strings.ToLower(strings.TrimSpace(a.SHA256))
		if a.OS == "" || a.Arch == "" || a.Version == "" {
			return fail(errors.New("latest.json: agent update signature is missing os, arch or version"))
		}
		if err := verifyArtifactWithKeys(a.ArtifactSignature, keys); err != nil {
			return fail(fmt.Errorf("latest.json: agent update %s/%s signature: %w", a.OS, a.Arch, err))
		}
		a.Expires = d.Expires
		a.NextKey = cloneNextKey(d.NextKey)
		agentSigs = append(agentSigs, a)
	}
	var assets []Asset
	for _, a := range d.Assets {
		a.SHA256 = strings.ToLower(strings.TrimSpace(a.SHA256))
		if !validAsset(a) {
			continue
		}
		if a.URL = installerURL(url, a.Name); a.URL == "" {
			continue
		}
		assets = append(assets, a)
	}
	if d.NextKey != nil {
		if err := persistTrustedNextKey(pub, keyID, c.TrustDir, d.NextKey); err != nil {
			return fail(fmt.Errorf("latest.json: %w", err))
		}
	}
	return Status{
		LatestVersion:      d.Version,
		Installer:          strings.TrimSpace(d.Installer),
		InstallerSHA256:    strings.ToLower(strings.TrimSpace(d.SHA256)),
		InstallerURL:       installerURL(url, d.Installer),
		Assets:             assets,
		Notes:              decodeNotes(d.Notes),
		InstallerSignature: installerSig,
		AgentSignatures:    agentSigs,
		Expires:            d.Expires,
		NextKey:            cloneNextKey(d.NextKey),
		CheckedAt:          now,
	}
}

// AgentSignature returns the signed agent descriptor matching the served
// binary's platform, version, size and sha256.
func (s Status) AgentSignature(goos, goarch, version, sha256 string, size uint64) (ArtifactSignature, bool) {
	for _, a := range s.AgentSignatures {
		if a.OS == goos && a.Arch == goarch && a.Version == version && a.Size == size && strings.EqualFold(a.SHA256, sha256) {
			return a.ArtifactSignature, true
		}
	}
	return ArtifactSignature{}, false
}

// installerURL resolves the installer asset next to the descriptor URL. It
// returns "" for anything that is not a plain file name, so an apply can never
// be pointed outside the release directory by a descriptor field.
func installerURL(descriptorURL, installer string) string {
	name := strings.TrimSpace(installer)
	if name == "" || name == "." || name == ".." || path.Base(name) != name || strings.ContainsAny(name, `/\`) {
		return ""
	}
	u, err := url.Parse(descriptorURL)
	if err != nil || u.Scheme == "" || u.Host == "" {
		return ""
	}
	dir := strings.TrimSuffix(path.Dir(u.Path), "/")
	if dir == "." {
		dir = ""
	}
	u.Path = dir + "/" + name
	u.RawQuery = ""
	u.Fragment = ""
	return u.String()
}

func (c Checker) now() time.Time {
	if c.Now != nil {
		return c.Now().UTC()
	}
	return time.Now().UTC()
}

func fetch(ctx context.Context, client *http.Client, url string) ([]byte, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return nil, err
	}
	resp, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer func() { _ = resp.Body.Close() }()
	if resp.StatusCode == http.StatusNotFound {
		return nil, errNotFound
	}
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("unexpected HTTP status %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxDescriptorBytes+1))
	if err != nil {
		return nil, err
	}
	if len(body) > maxDescriptorBytes {
		return nil, errors.New("response is too large")
	}
	return body, nil
}
