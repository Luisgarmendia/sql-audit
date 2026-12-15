// Command controld is the headless control-plane daemon (no GUI, ADR A7).
package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"google.golang.org/grpc"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/config"
	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

func main() {
	log := slog.New(slog.NewTextHandler(os.Stderr, nil))
	if len(os.Args) > 1 && os.Args[1] == "issue-agent" {
		if err := issueAgent(os.Args[2:], os.Getenv, log); err != nil {
			log.Error("issue-agent failed", "error", err)
			os.Exit(1)
		}
		return
	}
	cfg, err := config.Load(os.Args[1:], os.Getenv)
	if errors.Is(err, flag.ErrHelp) {
		fmt.Println(err)
		return
	}
	if err != nil {
		log.Error("invalid configuration", "error", err)
		os.Exit(2)
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := run(ctx, cfg, log); err != nil {
		log.Error("controld failed", "error", err)
		stop()
		os.Exit(1)
	}
}

// openCA loads (or creates) the CA under the data directory.
func openCA(dataDir string, getenv func(string) string, log *slog.Logger) (*ca.CA, error) {
	mk, err := config.MasterKey(dataDir, getenv, log)
	if err != nil {
		return nil, fmt.Errorf("master key: %w", err)
	}
	defer clear(mk)
	authority, err := ca.LoadOrCreate(dataDir, mk)
	if err != nil {
		return nil, fmt.Errorf("load CA: %w", err)
	}
	return authority, nil
}

// serverHosts lists the SANs for the controld server certificate.
func serverHosts(grpcAddr string) []string {
	hosts := []string{"localhost", "127.0.0.1", "::1"}
	if h, err := os.Hostname(); err == nil && h != "" {
		hosts = append(hosts, h)
	}
	if host, _, err := net.SplitHostPort(grpcAddr); err == nil {
		if ip := net.ParseIP(host); host != "" && (ip == nil || !ip.IsUnspecified()) {
			hosts = append(hosts, host)
		}
	}
	seen := map[string]bool{}
	out := hosts[:0]
	for _, h := range hosts {
		if k := strings.ToLower(h); !seen[k] {
			seen[k] = true
			out = append(out, h)
		}
	}
	return out
}

// issueAgent implements `controld issue-agent --instance-id <id> --out <dir>`.
func issueAgent(args []string, getenv func(string) string, log *slog.Logger) error {
	fs := flag.NewFlagSet("issue-agent", flag.ContinueOnError)
	id := fs.String("instance-id", "", "agent instance id (required)")
	out := fs.String("out", "", "output directory for client.crt, client.key and ca.crt (required)")
	dataDir := fs.String("data-dir", func() string {
		if v := getenv("CONTROLD_DATA_DIR"); v != "" {
			return v
		}
		return "controld-data"
	}(), "CA data directory (env CONTROLD_DATA_DIR)")
	if err := fs.Parse(args); err != nil {
		return err
	}
	if *id == "" || *out == "" {
		return errors.New("--instance-id and --out are required")
	}
	authority, err := openCA(*dataDir, getenv, log)
	if err != nil {
		return err
	}
	if err := authority.WriteAgentFiles(*id, *out); err != nil {
		return fmt.Errorf("issue agent files: %w", err)
	}
	log.Info("agent certificate issued", "instance_id", *id, "out", *out)
	return nil
}

func run(ctx context.Context, cfg config.Config, log *slog.Logger) error {
	authority, err := openCA(cfg.DataDir, os.Getenv, log)
	if err != nil {
		return err
	}
	if err := authority.EnsureServerCert(cfg.DataDir, serverHosts(cfg.GRPCAddr)); err != nil {
		return fmt.Errorf("ensure server certificate: %w", err)
	}
	st, err := store.Open(cfg.DBPath)
	if err != nil {
		return fmt.Errorf("open store: %w", err)
	}
	defer func() { _ = st.Close() }()

	lis, err := net.Listen("tcp", cfg.GRPCAddr)
	if err != nil {
		return fmt.Errorf("listen %s: %w", cfg.GRPCAddr, err)
	}
	var (
		srvOpts   []grpc.ServerOption
		ingestOpt []ingest.Option
	)
	if cfg.Insecure {
		log.Warn("INSECURE MODE: plaintext gRPC, no mTLS and no agent authentication; development only")
		ingestOpt = append(ingestOpt, ingest.AllowInsecure())
	} else {
		creds, err := ingest.ServerTLS(cfg.TLSCert, cfg.TLSKey, cfg.TLSCA)
		if err != nil {
			_ = lis.Close()
			return fmt.Errorf("configure mTLS: %w", err)
		}
		srvOpts = append(srvOpts, grpc.Creds(creds))
	}
	srv := grpc.NewServer(srvOpts...)
	pb.RegisterAuditServiceServer(srv, ingest.NewServer(st, log, time.Now, ingestOpt...))

	errc := make(chan error, 1)
	go func() { errc <- srv.Serve(lis) }()
	log.Info("controld started", "grpc_addr", lis.Addr().String(), "mtls", !cfg.Insecure)

	select {
	case err := <-errc:
		return fmt.Errorf("serve: %w", err)
	case <-ctx.Done():
	}
	log.Info("shutting down")
	done := make(chan struct{})
	go func() { srv.GracefulStop(); close(done) }()
	select {
	case <-done:
	case <-time.After(10 * time.Second):
		srv.Stop()
	}
	return nil
}
