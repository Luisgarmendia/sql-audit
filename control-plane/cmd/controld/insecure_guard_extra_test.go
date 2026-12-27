package main

import (
	"context"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/config"
)

func TestInsecureIsLoopbackListenAddr(t *testing.T) {
	tests := []struct {
		addr string
		want bool
	}{
		{addr: "0.0.0.0:9443", want: false},
		{addr: "[::]:9443", want: false},
		{addr: ":9443", want: false},
		{addr: "203.0.113.1:9443", want: false},
		{addr: "unresolvable.invalid:9443", want: false},
		{addr: "127.0.0.1", want: false},
		{addr: "", want: false},
		{addr: "localhost:9443", want: true},
		{addr: "LOCALHOST:9443", want: true},
		{addr: "127.0.0.1:9443", want: true},
		{addr: "[::1]:9443", want: true},
	}
	for _, tt := range tests {
		t.Run(tt.addr, func(t *testing.T) {
			if got := isLoopbackListenAddr(tt.addr); got != tt.want {
				t.Fatalf("isLoopbackListenAddr(%q) = %v, want %v", tt.addr, got, tt.want)
			}
		})
	}
}

func TestInsecureCheckListenAddrsNamesOffendingFlag(t *testing.T) {
	tests := []struct {
		name     string
		grpcAddr string
		httpAddr string
		wantFlag string
		wantAddr string
	}{
		{
			name:     "grpc non-loopback",
			grpcAddr: "0.0.0.0:9443",
			httpAddr: "127.0.0.1:8080",
			wantFlag: "--grpc-addr",
			wantAddr: "0.0.0.0:9443",
		},
		{
			name:     "http non-loopback",
			grpcAddr: "127.0.0.1:9443",
			httpAddr: "0.0.0.0:8443",
			wantFlag: "--http-addr",
			wantAddr: "0.0.0.0:8443",
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			err := checkInsecureListenAddrs(tt.grpcAddr, tt.httpAddr)
			if err == nil {
				t.Fatal("checkInsecureListenAddrs returned nil for a non-loopback address")
			}
			msg := err.Error()
			if !strings.Contains(msg, tt.wantFlag) {
				t.Fatalf("error %q does not name the offending flag %q", msg, tt.wantFlag)
			}
			if !strings.Contains(msg, tt.wantAddr) {
				t.Fatalf("error %q does not name the offending address %q", msg, tt.wantAddr)
			}
			if !strings.Contains(strings.ToLower(msg), "loopback") {
				t.Fatalf("error %q does not explain the loopback requirement", msg)
			}
		})
	}
	if err := checkInsecureListenAddrs("127.0.0.1:9443", "localhost:8080"); err != nil {
		t.Fatalf("checkInsecureListenAddrs rejected loopback addresses: %v", err)
	}
}

func TestInsecureGuardBeforeSideEffects(t *testing.T) {
	root := t.TempDir()
	dataDir := filepath.Join(root, "data")
	storeDir := filepath.Join(root, "store")
	args := []string{
		"--insecure",
		"--grpc-addr", "127.0.0.1:0",
		"--http-addr", "0.0.0.0:8443",
		"--advertise-addr", "https://127.0.0.1:9443",
		"--data-dir", dataDir,
		"--db-path", filepath.Join(storeDir, "controld.db"),
		// Unreadable TLS files keep the guard from being bypassed; run must
		// reject the listen address before reading them or creating anything.
		"--http-tls-cert", "unused.crt",
		"--http-tls-key", "unused.key",
	}
	cfg, err := config.Load(args, func(string) string { return "" })
	if err != nil {
		t.Fatalf("config.Load: %v", err)
	}
	logs := &lockedLogBuffer{}
	log := slog.New(slog.NewTextHandler(logs, nil))

	err = run(context.Background(), cfg, log)
	if err == nil {
		t.Fatal("run succeeded with --insecure and a non-loopback http listen address")
	}
	msg := err.Error()
	for _, want := range []string{"--http-addr", "0.0.0.0:8443", "loopback"} {
		if !strings.Contains(msg, want) {
			t.Fatalf("error %q does not contain %q", msg, want)
		}
	}
	for _, dir := range []string{dataDir, storeDir} {
		if _, statErr := os.Stat(dir); !os.IsNotExist(statErr) {
			t.Fatalf("directory %s was created before the insecure guard: %v", dir, statErr)
		}
	}
	out := logs.String()
	if strings.Contains(out, "INSECURE MODE") {
		t.Fatalf("INSECURE MODE warning logged despite rejected address: %s", out)
	}
}
