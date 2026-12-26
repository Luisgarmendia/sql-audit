package main

import (
	"bytes"
	"context"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/config"
)

type lockedLogBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *lockedLogBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *lockedLogBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

// startWatchLog is a goroutine-safe log sink that closes started when the
// daemon logs that it is serving.
type startWatchLog struct {
	lockedLogBuffer
	once    sync.Once
	started chan struct{}
}

func newStartWatchLog() *startWatchLog {
	return &startWatchLog{started: make(chan struct{})}
}

func (b *startWatchLog) Write(p []byte) (int, error) {
	n, err := b.lockedLogBuffer.Write(p)
	if strings.Contains(b.lockedLogBuffer.String(), "controld started") {
		b.once.Do(func() { close(b.started) })
	}
	return n, err
}

func TestInsecureRefusesNonLoopbackListenAddress(t *testing.T) {
	tests := []struct {
		name     string
		args     []string
		wantAddr string
	}{
		{
			name:     "grpc wildcard ipv4",
			args:     []string{"--grpc-addr", "0.0.0.0:9443"},
			wantAddr: "0.0.0.0:9443",
		},
		{
			name:     "grpc wildcard ipv6",
			args:     []string{"--grpc-addr", "[::]:9443"},
			wantAddr: "[::]:9443",
		},
		{
			name:     "grpc non-loopback ip",
			args:     []string{"--grpc-addr", "203.0.113.1:9443"},
			wantAddr: "203.0.113.1:9443",
		},
		{
			name:     "grpc empty host",
			args:     []string{"--grpc-addr", ":9443"},
			wantAddr: ":9443",
		},
		{
			name: "http non-loopback with tls",
			args: []string{
				"--http-addr", "0.0.0.0:8443",
			},
			wantAddr: "0.0.0.0:8443",
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			dataDir := filepath.Join(t.TempDir(), "data")
			args := append([]string{
				"--insecure",
				"--data-dir", dataDir,
				"--db-path", filepath.Join(dataDir, "controld.db"),
				"--http-addr", "127.0.0.1:0",
				// Unreadable TLS files make the pre-guard daemon fail before it
				// binds any listener, so the RED run cannot serve or hang.
				"--http-tls-cert", "unused.crt",
				"--http-tls-key", "unused.key",
			}, tt.args...)
			cfg, err := config.Load(args, func(string) string { return "" })
			if err != nil {
				t.Fatalf("config.Load: %v", err)
			}
			logs := &lockedLogBuffer{}
			log := slog.New(slog.NewTextHandler(logs, nil))

			err = run(context.Background(), cfg, log)
			if err == nil {
				t.Fatal("run succeeded with --insecure and a non-loopback listen address")
			}
			if !strings.Contains(err.Error(), tt.wantAddr) {
				t.Fatalf("error %q does not name the offending listen address %q", err, tt.wantAddr)
			}
			if !strings.Contains(strings.ToLower(err.Error()), "loopback") {
				t.Fatalf("error %q does not explain the loopback requirement", err)
			}
			if _, statErr := os.Stat(dataDir); !os.IsNotExist(statErr) {
				t.Fatalf("data directory %s was touched before the guard: %v", dataDir, statErr)
			}
			if strings.Contains(logs.String(), "controld started") {
				t.Fatalf("daemon started despite non-loopback --insecure: %s", logs.String())
			}
		})
	}
}

func TestInsecureOnLoopbackStartsAndWarns(t *testing.T) {
	dir := t.TempDir()
	args := []string{
		"--insecure",
		"--data-dir", dir,
		"--db-path", filepath.Join(dir, "controld.db"),
		"--grpc-addr", "127.0.0.1:0",
		"--advertise-addr", "https://127.0.0.1:9443",
		"--http-addr", "127.0.0.1:0",
	}
	cfg, err := config.Load(args, func(string) string { return "" })
	if err != nil {
		t.Fatalf("config.Load: %v", err)
	}
	logs := newStartWatchLog()
	log := slog.New(slog.NewTextHandler(logs, nil))
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	errC := make(chan error, 1)
	go func() { errC <- run(ctx, cfg, log) }()

	select {
	case <-logs.started:
	case err := <-errC:
		t.Fatalf("run exited before serving: %v; logs: %s", err, logs.String())
	case <-time.After(15 * time.Second):
		cancel()
		t.Fatalf("timed out waiting for controld to start; logs: %s", logs.String())
	}
	cancel()
	select {
	case err := <-errC:
		if err != nil {
			t.Fatalf("run on loopback with --insecure: %v; logs: %s", err, logs.String())
		}
	case <-time.After(15 * time.Second):
		t.Fatal("controld did not shut down after cancellation")
	}
	out := logs.String()
	if !strings.Contains(out, "INSECURE MODE") {
		t.Fatalf("loopback insecure startup did not warn: %s", out)
	}
	if !strings.Contains(out, "controld started") {
		t.Fatalf("loopback insecure startup did not reach serving: %s", out)
	}
}
