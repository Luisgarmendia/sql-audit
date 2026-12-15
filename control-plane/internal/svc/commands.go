package svc

import (
	"context"
	"crypto/tls"
	"errors"
	"flag"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/config"
)

const (
	serviceStartTimeout = 20 * time.Second
	probeTimeout        = 2 * time.Second
	probeInterval       = 300 * time.Millisecond
)

type installFunc func(context.Context, InstallOptions, *slog.Logger) error
type uninstallFunc func(context.Context, UninstallOptions, *slog.Logger) error

// InstallService implements `controld install-service`.
func InstallService(ctx context.Context, args []string, log *slog.Logger) error {
	host, err := os.Hostname()
	if err != nil {
		host = ""
	}
	opts, err := resolveInstallOptions(args, host, isWindows())
	if err != nil {
		return err
	}
	if err := installServiceWith(ctx, opts, log, requirePrivileges, installPlatform); err != nil {
		return err
	}
	useTLS := opts.HTTPTLSCert != ""
	if err := waitForServiceHTTP(ctx, opts.HTTPAddr, useTLS, serviceStartTimeout); err != nil {
		return err
	}
	scheme := "http"
	if useTLS {
		scheme = "https"
	}
	fmt.Printf("SQL Audit Platform Control Plane installed\n")
	fmt.Printf("  service:   %s (running, starts automatically)\n", ServiceName)
	fmt.Printf("  install:   %s\n", opts.InstallDir)
	fmt.Printf("  data:      %s\n", opts.DataDir)
	fmt.Printf("  API:       %s://%s\n", scheme, opts.HTTPAddr)
	fmt.Printf("  admin token file: %s\n", filepath.Join(opts.DataDir, "admin.token"))
	return nil
}

func installServiceWith(ctx context.Context, opts InstallOptions, log *slog.Logger, checkPriv func() error, apply installFunc) error {
	if err := checkPriv(); err != nil {
		return err
	}
	if err := validateInstallOptions(opts); err != nil {
		return err
	}
	return apply(ctx, opts, log)
}

// UninstallService implements `controld uninstall-service`.
func UninstallService(ctx context.Context, args []string, log *slog.Logger) error {
	opts, err := resolveUninstallOptions(args)
	if err != nil {
		return err
	}
	return uninstallServiceWith(ctx, opts, log, requirePrivileges, uninstallPlatform)
}

func uninstallServiceWith(ctx context.Context, opts UninstallOptions, log *slog.Logger, checkPriv func() error, apply uninstallFunc) error {
	if err := checkPriv(); err != nil {
		return err
	}
	if strings.TrimSpace(opts.DataDir) == "" {
		return errors.New("data directory must not be empty")
	}
	if err := apply(ctx, opts, log); err != nil {
		return err
	}
	if opts.KeepData {
		fmt.Printf("Kept data directory %s\n", opts.DataDir)
		return nil
	}
	clean := filepath.Clean(opts.DataDir)
	if clean == string(filepath.Separator) || clean == "." {
		return fmt.Errorf("refusing to remove unsafe data directory %q", opts.DataDir)
	}
	if err := os.RemoveAll(clean); err != nil {
		return fmt.Errorf("remove data directory %s: %w", opts.DataDir, err)
	}
	fmt.Printf("SQL Audit Platform Control Plane uninstalled (removed %s)\n", opts.DataDir)
	return nil
}

func resolveUninstallOptions(args []string) (UninstallOptions, error) {
	opts := UninstallOptions{DataDir: DefaultDataDir()}
	fs := flag.NewFlagSet("uninstall-service", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.BoolVar(&opts.KeepData, "keep-data", false, "keep the data directory (database, CA, keys and admin token)")
	fs.StringVar(&opts.DataDir, "data-dir", opts.DataDir, "data directory to remove unless --keep-data is passed")
	if err := fs.Parse(args); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			return UninstallOptions{}, flagSetUsage(fs, "uninstall-service")
		}
		return UninstallOptions{}, fmt.Errorf("parse flags: %w", err)
	}
	return opts, nil
}

// Status implements `controld status`. It prints the service state, HTTP
// reachability and the admin token file path (never the token) and reports
// whether the control plane is running.
func Status(ctx context.Context, args []string, out io.Writer) (bool, error) {
	dataDir := DefaultDataDir()
	httpAddr := DefaultHTTPAddr
	fs := flag.NewFlagSet("status", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&dataDir, "data-dir", dataDir, "data directory holding the admin token")
	fs.StringVar(&httpAddr, "http-addr", httpAddr, "loopback HTTP/API listen address")
	if err := fs.Parse(args); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			return false, flagSetUsage(fs, "status")
		}
		return false, fmt.Errorf("parse flags: %w", err)
	}
	if strings.TrimSpace(dataDir) == "" {
		return false, errors.New("data directory must not be empty")
	}
	if err := config.ValidateHTTPAddr(httpAddr); err != nil {
		return false, err
	}

	svcRunning := false
	state, err := serviceStatus(ctx)
	if err != nil {
		fmt.Fprintf(out, "Service %s: unknown (%v)\n", ServiceName, err)
	} else if !state.Installed {
		fmt.Fprintf(out, "Service %s: not installed\n", ServiceName)
	} else {
		fmt.Fprintf(out, "Service %s: %s\n", ServiceName, state.State)
		svcRunning = state.Running
	}

	httpUp := false
	statusCode, probeErr := probeSession(ctx, httpAddr, false)
	if probeErr == nil && HTTPStatusIsUp(statusCode) {
		httpUp = true
		fmt.Fprintf(out, "HTTP http://%s/api/session: up (HTTP %d)\n", httpAddr, statusCode)
	} else if probeErr != nil {
		fmt.Fprintf(out, "HTTP http://%s/api/session: unreachable (%v)\n", httpAddr, probeErr)
	} else {
		fmt.Fprintf(out, "HTTP http://%s/api/session: down (HTTP %d)\n", httpAddr, statusCode)
	}
	fmt.Fprintf(out, "Admin token: %s\n", filepath.Join(dataDir, "admin.token"))
	return svcRunning || httpUp, nil
}

// probeSession calls GET /api/session and returns its HTTP status code. For
// HTTPS listeners the local health probe skips certificate verification because
// the operator-provided certificate may not name the bind address.
func probeSession(ctx context.Context, httpAddr string, useTLS bool) (int, error) {
	reqCtx, cancel := context.WithTimeout(ctx, probeTimeout)
	defer cancel()
	scheme := "http"
	transport := http.DefaultTransport
	if useTLS {
		scheme = "https"
		transport = &http.Transport{TLSClientConfig: &tls.Config{InsecureSkipVerify: true}} //nolint:gosec // local health probe
	}
	req, err := http.NewRequestWithContext(reqCtx, http.MethodGet, scheme+"://"+httpAddr+"/api/session", nil)
	if err != nil {
		return 0, err
	}
	client := &http.Client{Timeout: probeTimeout, Transport: transport}
	resp, err := client.Do(req)
	if err != nil {
		return 0, err
	}
	defer func() { _ = resp.Body.Close() }()
	_, _ = io.Copy(io.Discard, resp.Body)
	return resp.StatusCode, nil
}

func copySelfTo(dst string, mode os.FileMode) error {
	src, err := os.Executable()
	if err != nil {
		return fmt.Errorf("locate running executable: %w", err)
	}
	if srcInfo, err := os.Stat(src); err == nil {
		if dstInfo, err := os.Stat(dst); err == nil && os.SameFile(srcInfo, dstInfo) {
			return nil
		}
	}
	in, err := os.Open(src)
	if err != nil {
		return fmt.Errorf("open %s: %w", src, err)
	}
	defer func() { _ = in.Close() }()
	if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
		return fmt.Errorf("create install directory: %w", err)
	}
	out, err := os.OpenFile(dst, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, mode)
	if err != nil {
		return fmt.Errorf("create %s: %w", dst, err)
	}
	_, werr := io.Copy(out, in)
	cerr := out.Close()
	if werr == nil {
		werr = cerr
	}
	if werr != nil {
		return fmt.Errorf("copy to %s: %w", dst, werr)
	}
	if err := os.Chmod(dst, mode); err != nil {
		return fmt.Errorf("chmod %s: %w", dst, err)
	}
	return nil
}

func waitForServiceHTTP(ctx context.Context, httpAddr string, useTLS bool, timeout time.Duration) error {
	deadline := time.NewTimer(timeout)
	defer deadline.Stop()
	ticker := time.NewTicker(probeInterval)
	defer ticker.Stop()
	scheme := "http"
	if useTLS {
		scheme = "https"
	}
	url := scheme + "://" + httpAddr + "/api/session"
	for {
		code, err := probeSession(ctx, httpAddr, useTLS)
		if err == nil && code == http.StatusUnauthorized {
			return nil
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("wait for service at %s: %w", url, ctx.Err())
		case <-deadline.C:
			if err != nil {
				return fmt.Errorf("service did not answer HTTP 401 at %s within %s: %w", url, timeout, err)
			}
			return fmt.Errorf("service answered HTTP %d at %s, expected 401 within %s", code, url, timeout)
		case <-ticker.C:
		}
	}
}
