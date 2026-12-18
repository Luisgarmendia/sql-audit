package version

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"strings"
	"sync"
	"time"
)

// probeTimeout bounds one run of the served binary with --version.
const probeTimeout = 10 * time.Second

// Runner runs the binary at path with --version and returns its stdout. It is
// injectable so tests never execute a real executable.
type Runner func(ctx context.Context, path string) (string, error)

// ExecRunner runs the real executable.
func ExecRunner(ctx context.Context, path string) (string, error) {
	var out bytes.Buffer
	cmd := exec.CommandContext(ctx, path, "--version")
	cmd.Stdout = &capWriter{b: &out, n: 4096}
	if err := cmd.Run(); err != nil {
		return "", err
	}
	return out.String(), nil
}

// ServedInfo describes the served file: its own version and the digest and
// size of the exact bytes.
type ServedInfo struct {
	Version string
	Sha256  string
	Size    int64
}

// Served reports the version of the served agent binary by running it with
// --version. The result is cached per file size, modification time and sha256,
// so an unchanged file is never probed twice and a replaced one is.
type Served struct {
	path string
	run  Runner

	mu       sync.Mutex
	cached   bool
	cSize    int64
	cMtime   time.Time
	cSha     string
	cVersion string
}

// NewServed returns a Served for path. A nil run uses ExecRunner.
func NewServed(path string, run Runner) *Served {
	if run == nil {
		run = ExecRunner
	}
	return &Served{path: path, run: run}
}

// Path returns the served file path.
func (s *Served) Path() string { return s.path }

// Info hashes the file and returns its version. The error is non-nil when the
// file cannot be read or its version cannot be obtained.
func (s *Served) Info(ctx context.Context) (ServedInfo, error) {
	if s.path == "" {
		return ServedInfo{}, errors.New("agent binary is not configured")
	}
	f, err := os.Open(s.path)
	if err != nil {
		return ServedInfo{}, err
	}
	defer func() { _ = f.Close() }()
	st, err := f.Stat()
	if err != nil {
		return ServedInfo{}, err
	}
	h := sha256.New()
	n, err := io.Copy(h, f)
	if err != nil {
		return ServedInfo{}, err
	}
	info := ServedInfo{Sha256: hex.EncodeToString(h.Sum(nil)), Size: n}

	s.mu.Lock()
	defer s.mu.Unlock()
	if s.cached && s.cSize == n && s.cMtime.Equal(st.ModTime()) && s.cSha == info.Sha256 {
		info.Version = s.cVersion
		return info, nil
	}
	pctx, cancel := context.WithTimeout(ctx, probeTimeout)
	defer cancel()
	out, err := s.run(pctx, s.path)
	if err != nil {
		return info, fmt.Errorf("run %s --version: %w", s.path, err)
	}
	v := strings.TrimSpace(out)
	if v == "" || strings.ContainsAny(v, " \t\r\n") {
		return info, fmt.Errorf("unexpected --version output %q", out)
	}
	s.cached, s.cSize, s.cMtime, s.cSha, s.cVersion = true, n, st.ModTime(), info.Sha256, v
	info.Version = v
	return info, nil
}

// Version returns the served version, or "" and the reason when unknown.
func (s *Served) Version(ctx context.Context) (string, error) {
	info, err := s.Info(ctx)
	return info.Version, err
}

// capWriter keeps at most n bytes and discards the rest.
type capWriter struct {
	b *bytes.Buffer
	n int
}

func (w *capWriter) Write(p []byte) (int, error) {
	if room := w.n - w.b.Len(); room > 0 {
		w.b.Write(p[:min(room, len(p))])
	}
	return len(p), nil
}
