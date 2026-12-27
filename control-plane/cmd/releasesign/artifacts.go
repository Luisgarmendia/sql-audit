package main

import (
	"archive/tar"
	"archive/zip"
	"bytes"
	"compress/gzip"
	"crypto/ed25519"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/packhost"
	"github.com/sqlaudit/control-plane/internal/update"
)

// addUpdateSignatures enriches latest.json with the release-signed canonical
// descriptors of the platform installer and the agent binaries. It writes
// nothing when any artifact cannot be read, matched or signed.
func addUpdateSignatures(latestPath, installerPath string, agentSpecs []string, keyEnv, keyID, expiresFlag, nextKeyID, nextPublicKey string, stdout io.Writer) error {
	if installerPath == "" && len(agentSpecs) == 0 {
		return errors.New("-update-signatures needs -installer or -agent")
	}
	now := time.Now().UTC()
	expires, nextKey, err := manifestMetadata(expiresFlag, nextKeyID, nextPublicKey, now)
	if err != nil {
		return err
	}
	raw, err := os.ReadFile(latestPath)
	if err != nil {
		return fmt.Errorf("read latest descriptor: %w", err)
	}
	var doc map[string]json.RawMessage
	if err := json.Unmarshal(raw, &doc); err != nil {
		return fmt.Errorf("parse latest.json: %w", err)
	}
	var version, installerName, installerSHA string
	if err := json.Unmarshal(doc["version"], &version); err != nil {
		return fmt.Errorf("parse latest.json version: %w", err)
	}
	version = strings.TrimSpace(version)
	if version == "" {
		return errors.New("latest.json: version is empty")
	}
	if rawInstaller, ok := doc["installer"]; ok {
		if err := json.Unmarshal(rawInstaller, &installerName); err != nil {
			return fmt.Errorf("parse latest.json installer: %w", err)
		}
		installerName = strings.TrimSpace(installerName)
	}
	if rawSHA, ok := doc["sha256"]; ok {
		if err := json.Unmarshal(rawSHA, &installerSHA); err != nil {
			return fmt.Errorf("parse latest.json sha256: %w", err)
		}
		installerSHA = strings.ToLower(strings.TrimSpace(installerSHA))
	}

	priv, err := signingKey(keyEnv)
	if err != nil {
		return err
	}
	pub, ok := priv.Public().(ed25519.PublicKey)
	if !ok {
		return errors.New("signing key is not an ed25519 key")
	}

	if installerPath != "" {
		installer, err := os.ReadFile(installerPath)
		if err != nil {
			return fmt.Errorf("read installer: %w", err)
		}
		sum := packhost.SHA256Hex(installer)
		if installerSHA != "" && sum != installerSHA {
			return fmt.Errorf("installer sha256 %s does not match latest.json %s", sum, installerSHA)
		}
		if installerName != "" && filepath.Base(installerPath) != installerName {
			return fmt.Errorf("installer %s does not match latest.json %s", filepath.Base(installerPath), installerName)
		}
		sig, err := update.SignArtifact(priv, keyID, version, uint64(len(installer)), sum)
		if err != nil {
			return err
		}
		if err := sig.Verify(pub, keyID); err != nil {
			return err
		}
		encoded, err := json.Marshal(sig)
		if err != nil {
			return fmt.Errorf("encode installer signature: %w", err)
		}
		doc["installer_signature"] = encoded
	}

	if len(agentSpecs) > 0 {
		seen := map[string]bool{}
		agents := make([]update.AgentUpdateSignature, 0, len(agentSpecs))
		for _, spec := range agentSpecs {
			slot, file, ok := strings.Cut(spec, "=")
			parts := strings.Split(slot, "/")
			if !ok || file == "" || len(parts) != 2 || !validSlotToken(parts[0]) || !validSlotToken(parts[1]) {
				return fmt.Errorf("agent %q: want os/arch=path", spec)
			}
			key := parts[0] + "/" + parts[1]
			if seen[key] {
				return fmt.Errorf("agent %s is repeated", key)
			}
			seen[key] = true
			packaged, err := os.ReadFile(file)
			if err != nil {
				return fmt.Errorf("agent %s: %w", key, err)
			}
			binaryBytes, err := extractAgentBinary(file, packaged)
			if err != nil {
				return fmt.Errorf("agent %s: %w", key, err)
			}
			sig, err := update.SignArtifact(priv, keyID, version, uint64(len(binaryBytes)), packhost.SHA256Hex(binaryBytes))
			if err != nil {
				return err
			}
			if err := sig.Verify(pub, keyID); err != nil {
				return err
			}
			agents = append(agents, update.AgentUpdateSignature{
				OS: parts[0], Arch: parts[1], ArtifactSignature: sig,
			})
		}
		sort.Slice(agents, func(i, j int) bool {
			if agents[i].OS != agents[j].OS {
				return agents[i].OS < agents[j].OS
			}
			return agents[i].Arch < agents[j].Arch
		})
		encoded, err := json.Marshal(agents)
		if err != nil {
			return fmt.Errorf("encode agent signatures: %w", err)
		}
		doc["agent_updates"] = encoded
	}

	out, err := encodeLatestDoc(doc, expires, nextKey)
	if err != nil {
		return err
	}
	if err := os.WriteFile(latestPath, out, 0o644); err != nil {
		return fmt.Errorf("write latest descriptor: %w", err)
	}
	fmt.Fprintf(stdout, "signed update descriptors: installer=%t agents=%d\n", installerPath != "", len(agentSpecs))
	return nil
}

func validSlotToken(v string) bool {
	if v == "" || len(v) > 32 {
		return false
	}
	for _, r := range v {
		if (r < 'a' || r > 'z') && (r < '0' || r > '9') && r != '_' {
			return false
		}
	}
	return true
}

// extractAgentBinary accepts a raw agent binary, a host installer (whose
// payload zip carries agent-bin/agent-bin.exe) or a Linux agent tarball.
func extractAgentBinary(file string, data []byte) ([]byte, error) {
	if strings.HasSuffix(file, ".tar.gz") {
		return extractFromTarball(data)
	}
	if packhost.HasPayload(data) {
		return extractFromInstaller(data)
	}
	return data, nil
}

func extractFromInstaller(data []byte) ([]byte, error) {
	if len(data) < packhost.TrailerLen || !packhost.HasPayload(data) {
		return nil, errors.New("installer has no SQLAUPT1 payload trailer")
	}
	payloadLen := binary.LittleEndian.Uint64(data[len(data)-packhost.TrailerLen : len(data)-8])
	if payloadLen == 0 || payloadLen > uint64(len(data)-packhost.TrailerLen) {
		return nil, errors.New("installer payload length is out of range")
	}
	start := len(data) - packhost.TrailerLen - int(payloadLen)
	zipBytes := data[start : len(data)-packhost.TrailerLen]
	zr, err := zip.NewReader(bytes.NewReader(zipBytes), int64(len(zipBytes)))
	if err != nil {
		return nil, fmt.Errorf("open installer payload: %w", err)
	}
	for _, f := range zr.File {
		if f.Name != "agent-bin/agent-bin.exe" {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			return nil, fmt.Errorf("open agent-bin/agent-bin.exe: %w", err)
		}
		defer func() { _ = rc.Close() }()
		body, err := io.ReadAll(rc)
		if err != nil {
			return nil, fmt.Errorf("read agent-bin/agent-bin.exe: %w", err)
		}
		if len(body) == 0 {
			return nil, errors.New("agent-bin/agent-bin.exe is empty")
		}
		return body, nil
	}
	return nil, errors.New("installer payload has no agent-bin/agent-bin.exe")
}

func extractFromTarball(data []byte) ([]byte, error) {
	gz, err := gzip.NewReader(bytes.NewReader(data))
	if err != nil {
		return nil, fmt.Errorf("open agent tarball: %w", err)
	}
	defer func() { _ = gz.Close() }()
	tr := tar.NewReader(gz)
	for {
		hdr, err := tr.Next()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return nil, fmt.Errorf("read agent tarball: %w", err)
		}
		if hdr.Typeflag != tar.TypeReg || path.Base(hdr.Name) != "agent-bin" {
			continue
		}
		body, err := io.ReadAll(tr)
		if err != nil {
			return nil, fmt.Errorf("read %s: %w", hdr.Name, err)
		}
		if len(body) == 0 {
			return nil, fmt.Errorf("%s is empty", hdr.Name)
		}
		return body, nil
	}
	return nil, errors.New("agent tarball has no agent-bin")
}
