// Command controld is the headless control-plane daemon (no GUI, ADR A7).
package main

import (
	"context"
	"crypto/tls"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/config"
	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/ingest"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
	"github.com/sqlaudit/control-plane/internal/svc"
	"github.com/sqlaudit/control-plane/internal/update"
	"github.com/sqlaudit/control-plane/internal/version"
)

func main() {
	log := slog.New(slog.NewTextHandler(os.Stderr, nil))
	if len(os.Args) > 1 {
		switch os.Args[1] {
		case "--version":
			fmt.Println(version.Current())
			return
		case "issue-agent":
			if err := issueAgent(os.Args[2:], os.Getenv, log); err != nil {
				log.Error("issue-agent failed", "error", err)
				os.Exit(1)
			}
			return
		case "restore-backup":
			if err := restoreBackupCommand(os.Args[2:], os.Stdout); err != nil {
				commandError("restore-backup failed", err, log)
			}
			return
		case "verify-archive":
			if err := verifyArchiveCommand(os.Args[2:], os.Stdout); err != nil {
				commandError("verify-archive failed", err, log)
			}
			return
		case "verify-evidence":
			if err := verifyEvidenceCommand(os.Args[2:], os.Stdout); err != nil {
				commandError("verify-evidence failed", err, log)
			}
			return
		case "mfa-reset":
			if err := mfaResetCommand(os.Args[2:], os.Stdout, os.Getenv); err != nil {
				commandError("mfa-reset failed", err, log)
			}
			return
		case "service":
			if err := serviceCommand(os.Args[2:], log); err != nil {
				commandError("service failed", err, log)
			}
			return
		case "install-service":
			ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
			err := svc.InstallService(ctx, os.Args[2:], log)
			stop()
			if err != nil {
				commandError("install-service failed", err, log)
			}
			return
		case "uninstall-service":
			ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
			err := svc.UninstallService(ctx, os.Args[2:], log)
			stop()
			if err != nil {
				commandError("uninstall-service failed", err, log)
			}
			return
		case "status":
			ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
			running, err := svc.Status(ctx, os.Args[2:], os.Stdout)
			stop()
			if err != nil {
				if errors.Is(err, flag.ErrHelp) {
					fmt.Println(err)
					return
				}
				commandError("status failed", err, log)
			}
			if !running {
				os.Exit(1)
			}
			return
		}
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

func commandError(message string, err error, log *slog.Logger) {
	if errors.Is(err, flag.ErrHelp) {
		fmt.Println(err)
		return
	}
	log.Error(message, "error", err)
	os.Exit(1)
}

func serviceCommand(args []string, log *slog.Logger) error {
	cfg, err := config.LoadService(args, os.Getenv, svc.DefaultDataDir())
	if err != nil {
		return err
	}
	return svc.RunService(func(ctx context.Context) error {
		return run(ctx, cfg, log)
	}, log)
}

// openCA loads (or creates) the CA under the data directory and returns it with
// the master key; the caller must clear the key when done with it.
func openCA(dataDir string, getenv func(string) string, log *slog.Logger) (*ca.CA, []byte, error) {
	mk, err := config.MasterKey(dataDir, getenv, log)
	if err != nil {
		return nil, nil, fmt.Errorf("master key: %w", err)
	}
	authority, err := ca.LoadOrCreate(dataDir, mk)
	if err != nil {
		clear(mk)
		return nil, nil, fmt.Errorf("load CA: %w", err)
	}
	return authority, mk, nil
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
		return svc.DefaultDataDir()
	}(), "CA data directory (env CONTROLD_DATA_DIR; default: the service data directory)")
	dbPath := fs.String("db-path", getenv("CONTROLD_DB_PATH"),
		"existing database of the daemon, holding the certificate registry (env CONTROLD_DB_PATH; default <data-dir>/controld.db)")
	if err := fs.Parse(args); err != nil {
		return err
	}
	if *id == "" || *out == "" {
		return errors.New("--instance-id and --out are required")
	}
	if *dbPath == "" {
		*dbPath = filepath.Join(*dataDir, "controld.db")
	}
	// Open the daemon's database without creating it and require the instance
	// before touching the CA or writing anything.
	st, err := store.OpenExisting(*dbPath)
	if err != nil {
		return fmt.Errorf("open store (is --data-dir/--db-path the daemon's?): %w", err)
	}
	defer func() { _ = st.Close() }()
	if _, err := st.GetInstance(context.Background(), *id); err != nil {
		return fmt.Errorf("instance %q: %w", *id, err)
	}
	authority, mk, err := openCA(*dataDir, getenv, log)
	if err != nil {
		return err
	}
	clear(mk)
	if err := authority.WriteAgentFiles(context.Background(), st, *id, *out); err != nil {
		return fmt.Errorf("issue agent files: %w", err)
	}
	log.Info("agent certificate issued", "instance_id", *id, "out", *out)
	return nil
}

// checkInsecureListenAddrs rejects --insecure when any listen address is not
// loopback. Hostnames other than localhost are not resolved, so a name that
// might resolve to a non-loopback address stays rejected.
func checkInsecureListenAddrs(grpcAddr, httpAddr string) error {
	for _, l := range []struct {
		flag string
		addr string
	}{
		{"--grpc-addr", grpcAddr},
		{"--http-addr", httpAddr},
	} {
		if !isLoopbackListenAddr(l.addr) {
			return fmt.Errorf("refusing --insecure with non-loopback %s %q: insecure mode is only allowed on loopback", l.flag, l.addr)
		}
	}
	return nil
}

func isLoopbackListenAddr(addr string) bool {
	host, _, err := net.SplitHostPort(addr)
	if err != nil {
		return false
	}
	if strings.EqualFold(host, "localhost") {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

// updateTrustDirName is the directory under the controld data directory that
// holds an accepted signed next_key (next-key.json, 0600, created on demand).
const updateTrustDirName = "update-trust"

// newUpdateChecker builds the update checker with the trusted-key directory
// under the controld data directory so a rotated key survives a restart.
func newUpdateChecker(dataDir string) update.Checker {
	return update.Checker{TrustDir: filepath.Join(dataDir, updateTrustDirName)}
}

func run(ctx context.Context, cfg config.Config, log *slog.Logger) error {
	if cfg.Insecure {
		if err := checkInsecureListenAddrs(cfg.GRPCAddr, cfg.HTTPAddr); err != nil {
			return err
		}
		log.Warn("INSECURE MODE: plaintext gRPC, no mTLS and no agent authentication on loopback only; development only")
	}
	var httpTLSConfig *tls.Config
	var portalTLS *api.PortalTLS
	if cfg.HTTPTLSCert != "" || cfg.HTTPTLSKey != "" {
		var err error
		portalTLS, err = api.NewPortalTLS(cfg.HTTPTLSCert, cfg.HTTPTLSKey, log)
		if err != nil {
			return err
		}
		httpTLSConfig = portalTLS.TLSConfig()
		portalCtx, stopPortalTLS := context.WithCancel(ctx)
		defer stopPortalTLS()
		go portalTLS.Run(portalCtx)
	}
	authority, masterKey, err := openCA(cfg.DataDir, os.Getenv, log)
	if err != nil {
		return err
	}
	defer clear(masterKey)
	st, err := store.Open(cfg.DBPath)
	if err != nil {
		return fmt.Errorf("open store: %w", err)
	}
	defer func() { _ = st.Close() }()
	serverCerts, err := authority.NewServerCerts(ctx, st, cfg.DataDir, serverHosts(cfg.GRPCAddr), log)
	if err != nil {
		return fmt.Errorf("ensure server certificate: %w", err)
	}
	hotReload := serverCertsServed(cfg.DataDir, cfg.TLSCert, cfg.TLSKey)
	if !cfg.Insecure && !hotReload {
		log.Warn("custom server certificate paths: automatic renewal does not apply to them; replace the files and restart controld", "tls_cert", cfg.TLSCert)
	}
	// The archive signing key is generated once and sealed in the data
	// directory; restoring an older backup without it creates a new one here.
	ensureArchiveKey(cfg.DataDir, masterKey, log)
	if err := st.SeedRetentionDays(ctx, cfg.RetentionDays); err != nil {
		return fmt.Errorf("seed retention days: %w", err)
	}
	smtpLive, err := loadSMTPSettings(ctx, st, masterKey, log, cfg)
	if err != nil {
		return err
	}
	if err := migrateNotificationTargets(ctx, st, masterKey, time.Now(), log); err != nil {
		return err
	}
	eventHub := stream.NewHub()
	defer eventHub.Close()
	router := &rules.Router{Store: st, Deliverer: rules.NewDeliverer(smtpLive), MasterKey: masterKey, Logger: log, Hub: eventHub}
	engine := rules.NewEngine(st, router)
	engine.Logger = log
	engine.PublicURL = cfg.PublicURL
	engine.Hub = eventHub

	lis, err := net.Listen("tcp", cfg.GRPCAddr)
	if err != nil {
		return fmt.Errorf("listen %s: %w", cfg.GRPCAddr, err)
	}
	httpLis, err := net.Listen("tcp", cfg.HTTPAddr)
	if err != nil {
		_ = lis.Close()
		return fmt.Errorf("listen http %s: %w", cfg.HTTPAddr, err)
	}
	agentExe, exeErr := os.Executable()
	if exeErr != nil {
		log.Warn("cannot resolve the controld executable path; agent updates use the configured agent binary directory", "error", exeErr)
	}
	resolveAgent := func(goos, goarch string) string {
		return resolveAgentBinaryForAbs(cfg.AgentBinaryDir, agentExe, goos, goarch)
	}
	log.Info("serving agent binaries for updates", "dir", cfg.AgentBinaryDir, "host_binary", resolveAgent(runtime.GOOS, runtime.GOARCH))
	// The update status is refreshed once at startup and hourly; the API and
	// the agent update RPCs only read the cached, verified descriptor, so a
	// slow or unreachable release host never blocks requests.
	checker := newUpdateChecker(cfg.DataDir)
	updateCache := update.NewCache(func(ctx context.Context) update.Status {
		status := checker.Check(ctx)
		if status.Err != "" {
			log.Warn("update check failed", "error", status.Err)
		}
		return status
	})
	updateCtx, stopUpdate := context.WithCancel(ctx)
	defer stopUpdate()
	go updateCache.Run(updateCtx, update.RefreshInterval)
	var (
		srvOpts   = grpcServerOptions()
		ingestOpt = []ingest.Option{
			ingest.WithRenewalSigner(authority.IssueClientCertFromCSR),
			ingest.WithAgentBinaryResolver(resolveAgent),
			ingest.WithAgentUpdateSignatures(func(goos, goarch, version, sha256 string, size uint64) (update.ArtifactSignature, bool) {
				return updateCache.Status().AgentSignature(goos, goarch, version, sha256, size)
			}),
			ingest.WithEventPublisher(eventHub),
			ingest.WithEventsListener(func(string, int) { engine.Wake() }),
		}
	)
	if cfg.Insecure {
		ingestOpt = append(ingestOpt, ingest.AllowInsecure())
	} else {
		var creds credentials.TransportCredentials
		if hotReload {
			creds, err = reloadingServerTLS(serverCerts, cfg.TLSCA)
		} else {
			creds, err = ingest.ServerTLS(cfg.TLSCert, cfg.TLSKey, cfg.TLSCA)
		}
		if err != nil {
			_ = lis.Close()
			_ = httpLis.Close()
			return fmt.Errorf("configure mTLS: %w", err)
		}
		srvOpts = append(srvOpts, grpc.Creds(creds))
	}
	adminToken, err := config.AdminToken(cfg.AdminTokenFile, os.Getenv, log)
	if err != nil {
		_ = lis.Close()
		_ = httpLis.Close()
		return fmt.Errorf("admin token: %w", err)
	}
	srv := grpc.NewServer(srvOpts...)
	ingestSrv := ingest.NewServer(st, log, time.Now, ingestOpt...)
	pb.RegisterAuditServiceServer(srv, ingestSrv)

	updateApplier := &update.Applier{Status: updateCache.Status, DataDir: cfg.DataDir}

	// /api requires the admin bearer token; Host is checked against loopback
	// plus the configured allowlist, and non-loopback binds require HTTPS.
	httpOpts := []api.Option{
		api.WithAllowedHTTPHosts(cfg.HTTPHostList()...),
		api.WithDataDir(cfg.DataDir),
		api.WithBackgroundContext(ctx),
		api.WithSMTPSettings(smtpLive, masterKey),
		api.WithEventHub(eventHub),
		api.WithUpdateStatus(updateCache.Status),
		api.WithUpdateRefresh(updateCache.CheckNow),
		api.WithUpdateApplier(updateApplier),
		api.WithServedVersion(ingestSrv.ServedAgentVersion),
	}
	if portalTLS != nil {
		httpOpts = append(httpOpts, api.WithPortalTLS(portalTLS))
	}
	httpSrv := newHTTPServer(
		api.NewHandlerWithFactory(st, log, api.FactoryDeps{
			Store:          st,
			MasterKey:      masterKey,
			CA:             authority,
			AgentBinaryDir: cfg.AgentBinaryDir,
			AdvertiseAddr:  cfg.AdvertiseAddr,
		}, adminToken, httpOpts...),
		httpTLSConfig, defaultHTTPTimeouts)
	errC := make(chan error, 3)
	reportSched := &reportScheduler{Store: st, DataDir: cfg.DataDir, Router: router, Log: log, Now: time.Now, Hub: eventHub}
	reportSchedCtx, stopReportSched := context.WithCancel(ctx)
	reportSchedDone := make(chan struct{})
	defer func() { stopReportSched(); <-reportSchedDone }()
	go func() {
		defer close(reportSchedDone)
		runReportSchedulerLoop(reportSchedCtx, reportSched, reportScheduleInterval)
	}()
	backupSched := &backupScheduler{Store: st, DataDir: cfg.DataDir, Log: log, Now: time.Now, Hub: eventHub}
	backupSchedCtx, stopBackupSched := context.WithCancel(ctx)
	backupSchedDone := make(chan struct{})
	defer func() { stopBackupSched(); <-backupSchedDone }()
	go func() {
		defer close(backupSchedDone)
		runBackupSchedulerLoop(backupSchedCtx, backupSched, backupScheduleInterval)
	}()
	if err := engine.LoadCoverageState(ctx); err != nil {
		return fmt.Errorf("rules engine: %w", err)
	}
	engineCtx, stopEngine := context.WithCancel(ctx)
	engineDone := make(chan struct{})
	go func() {
		defer close(engineDone)
		if err := engine.Run(engineCtx, cfg.RulesInterval); !errors.Is(err, context.Canceled) {
			errC <- fmt.Errorf("rules engine: %w", err)
		}
	}()
	healthMonitor := &health.Monitor{Store: st, Router: router, PublicURL: cfg.PublicURL, Logger: log}
	healthCtx, stopHealth := context.WithCancel(ctx)
	healthDone := make(chan struct{})
	defer func() { stopHealth(); <-healthDone }()
	go func() {
		defer close(healthDone)
		healthMonitor.Run(healthCtx, health.DefaultInterval)
	}()
	sealCtx, stopSeal := context.WithCancel(ctx)
	sealDone := make(chan struct{})
	defer func() { stopSeal(); <-sealDone }()
	go func() {
		defer close(sealDone)
		runIntegritySealLoop(sealCtx, st, integritySealInterval, log, eventHub)
	}()
	retentionCtx, stopRetention := context.WithCancel(ctx)
	retentionDone := make(chan struct{})
	defer func() { stopRetention(); <-retentionDone }()
	go func() {
		defer close(retentionDone)
		runRetentionLoop(retentionCtx, st, &archiver{DataDir: cfg.DataDir, MasterKey: masterKey, Hub: eventHub}, cfg.RetentionInterval, log)
	}()
	searchIndexCtx, stopSearchIndex := context.WithCancel(ctx)
	searchIndexDone := make(chan struct{})
	defer func() { stopSearchIndex(); <-searchIndexDone }()
	go func() {
		defer close(searchIndexDone)
		runSearchIndexBuilder(searchIndexCtx, st, store.ProbeFTS5, searchIndexBatch, searchIndexPause, log)
	}()
	sessionsCtx, stopSessions := context.WithCancel(ctx)
	sessionsDone := make(chan struct{})
	defer func() { stopSessions(); <-sessionsDone }()
	go func() {
		defer close(sessionsDone)
		runSessionPurgeLoop(sessionsCtx, st, sessionPurgeInterval, log)
	}()
	certsCtx, stopCerts := context.WithCancel(ctx)
	certsDone := make(chan struct{})
	defer func() { stopCerts(); <-certsDone }()
	go func() {
		defer close(certsDone)
		serverCerts.Run(certsCtx, serverCertCheckInterval)
	}()
	// haltEngine stops the loop and waits for it so the store outlives it.
	haltEngine := func() { stopEngine(); <-engineDone }
	go func() {
		err := srv.Serve(lis)
		if err == nil {
			err = errors.New("server stopped")
		}
		errC <- fmt.Errorf("grpc serve: %w", err)
	}()
	go func() {
		var err error
		if httpTLSConfig != nil {
			err = httpSrv.ServeTLS(httpLis, "", "")
		} else {
			err = httpSrv.Serve(httpLis)
		}
		if err == nil {
			err = errors.New("server stopped")
		}
		errC <- fmt.Errorf("http serve: %w", err)
	}()
	httpScheme := "http"
	if httpTLSConfig != nil {
		httpScheme = "https"
	}
	log.Info("controld started", "grpc_addr", lis.Addr().String(), "http_url", httpScheme+"://"+displayAddr(httpLis.Addr()), "http_tls", httpTLSConfig != nil, "mtls", !cfg.Insecure, "rules_interval", cfg.RulesInterval.String())

	select {
	case err := <-errC:
		eventHub.Close()
		_ = httpSrv.Close()
		srv.Stop()
		haltEngine()
		return err
	case <-ctx.Done():
	}
	log.Info("shutting down")
	eventHub.Close()
	haltEngine()
	shutdownCtx, cancel := context.WithTimeout(context.Background(), shutdownTimeout)
	defer cancel()
	done := make(chan struct{})
	go func() { srv.GracefulStop(); close(done) }()
	httpDone := make(chan error, 1)
	go func() { httpDone <- httpSrv.Shutdown(shutdownCtx) }()
	select {
	case <-done:
	case <-shutdownCtx.Done():
		srv.Stop()
	}
	if err := <-httpDone; err != nil {
		log.Warn("http shutdown did not complete cleanly", "error", err)
	}
	return nil
}

// loadSMTPSettings seeds the stored SMTP settings from flags/env once (stored
// settings always win, and clearing them is permanent) and returns the live
// holder. Unreadable stored settings are logged and leave SMTP disabled
// without touching the rows.
func loadSMTPSettings(ctx context.Context, st *store.Store, masterKey []byte, log *slog.Logger, cfg config.Config) (*rules.SMTPSettings, error) {
	if cfg.SMTPHost != "" {
		if _, err := st.SeedSMTP(ctx, masterKey, store.SMTPSettings{
			Host: cfg.SMTPHost, Port: cfg.SMTPPort, User: cfg.SMTPUser,
			Password: cfg.SMTPPassword, From: cfg.SMTPFrom, TLS: cfg.SMTPTLS,
		}); err != nil {
			return nil, fmt.Errorf("seed smtp settings: %w", err)
		}
	}
	stored, ok, err := st.LoadSMTP(ctx, masterKey)
	if err != nil {
		log.Error("stored smtp settings are unreadable; email delivery is disabled until they are fixed or cleared", "error", err)
		live := rules.NewSMTPSettings(rules.SMTPConfig{})
		live.MarkLoadFailed()
		return live, nil
	}
	if !ok {
		return rules.NewSMTPSettings(rules.SMTPConfig{}), nil
	}
	return rules.NewSMTPSettings(rules.SMTPConfig{
		Host: stored.Host, Port: stored.Port, User: stored.User,
		Password: stored.Password, From: stored.From, TLS: stored.TLS,
	}), nil
}

// displayAddr renders a listener address for a browser URL, replacing an
// unspecified or empty host with localhost.
func displayAddr(addr net.Addr) string {
	host, port, err := net.SplitHostPort(addr.String())
	if err != nil {
		return addr.String()
	}
	if ip := net.ParseIP(host); host == "" || (ip != nil && ip.IsUnspecified()) {
		host = "localhost"
	}
	if strings.Contains(host, ":") {
		return "[" + host + "]:" + port
	}
	return host + ":" + port
}
