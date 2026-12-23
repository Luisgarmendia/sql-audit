//go:build !windows

package svc

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"os/exec"
	"os/signal"
	osuser "os/user"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

// ensureServiceAccount creates the sqlaudit group and user when missing and
// returns their numeric ids. Existing accounts are reused untouched.
func ensureServiceAccount(ctx context.Context, log *slog.Logger) (uid, gid int, err error) {
	_, userErr := osuser.Lookup(ServiceUser)
	_, groupErr := osuser.LookupGroup(ServiceGroup)
	for _, c := range AccountCommands(userErr == nil, groupErr == nil) {
		if out, err := exec.CommandContext(ctx, c[0], c[1:]...).CombinedOutput(); err != nil {
			return 0, 0, fmt.Errorf("%s failed: %w: %s", c[0], err, strings.TrimSpace(string(out)))
		}
		log.Info("created service account entry", "command", c[0], "name", ServiceUser)
	}
	u, err := osuser.Lookup(ServiceUser)
	if err != nil {
		return 0, 0, fmt.Errorf("look up user %s: %w", ServiceUser, err)
	}
	g, err := osuser.LookupGroup(ServiceGroup)
	if err != nil {
		return 0, 0, fmt.Errorf("look up group %s: %w", ServiceGroup, err)
	}
	if uid, err = strconv.Atoi(u.Uid); err != nil {
		return 0, 0, fmt.Errorf("parse uid %q: %w", u.Uid, err)
	}
	if gid, err = strconv.Atoi(g.Gid); err != nil {
		return 0, 0, fmt.Errorf("parse gid %q: %w", g.Gid, err)
	}
	return uid, gid, nil
}

func isWindows() bool { return false }

func isElevated() bool { return os.Geteuid() == 0 }

func requirePrivileges() error {
	if isElevated() {
		return nil
	}
	return errors.New("this command requires root privileges: re-run it with sudo")
}

func runSystemctl(ctx context.Context, args ...string) (string, error) {
	out, err := exec.CommandContext(ctx, "systemctl", args...).CombinedOutput()
	text := strings.TrimSpace(string(out))
	if err != nil {
		if text != "" {
			return text, fmt.Errorf("systemctl failed: %w: %s", err, text)
		}
		return text, fmt.Errorf("systemctl failed: %w", err)
	}
	return text, nil
}

func existingUnitExecStart() (string, bool, error) {
	data, err := os.ReadFile(UnitPath)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return "", false, nil
		}
		return "", false, fmt.Errorf("read systemd unit %s: %w", UnitPath, err)
	}
	return ParseUnitExecStart(string(data)), true, nil
}

func installPlatform(ctx context.Context, opts InstallOptions, log *slog.Logger) error {
	existing, installed, err := existingUnitExecStart()
	if err != nil {
		return err
	}
	if installed && !OwnsUnixCommand(existing, opts.InstallDir) {
		return fmt.Errorf("unit %s already exists with a different ExecStart %q; refusing to modify it", UnitPath, existing)
	}
	// Creating the account is idempotent and harmless, so it runs first: the
	// operator's TLS files are then checked against the real sqlaudit ids,
	// still before the running service is stopped or its unit touched.
	uid, gid, err := ensureServiceAccount(ctx, log)
	if err != nil {
		return err
	}
	if err := checkHTTPTLSReadable(opts, uid, gid); err != nil {
		return err
	}
	if installed {
		_, _ = runSystemctl(ctx, "stop", UnitName)
		_, _ = runSystemctl(ctx, "disable", UnitName)
		log.Info("stopped and disabled existing unit", "unit", UnitName)
	}

	if err := os.MkdirAll(opts.InstallDir, 0o755); err != nil {
		return fmt.Errorf("create install directory %s: %w", opts.InstallDir, err)
	}
	if err := copySelfTo(UnixExePath(opts.InstallDir), 0o755); err != nil {
		return fmt.Errorf("install controld: %w", err)
	}
	// The unit now runs as sqlaudit: hand it the state dirs, including the
	// ones a previous root-run install created, before the service restarts.
	for _, dir := range OwnedDirs(opts) {
		// Parents stay traversable; only the state dir itself is private.
		if err := os.MkdirAll(filepath.Dir(dir), 0o755); err != nil {
			return fmt.Errorf("create parent of %s: %w", dir, err)
		}
		if err := os.MkdirAll(dir, 0o700); err != nil {
			return fmt.Errorf("create state directory %s: %w", dir, err)
		}
		if err := chownTree(dir, uid, gid, os.Lchown); err != nil {
			return fmt.Errorf("chown state directory %s to %s: %w", dir, ServiceUser, err)
		}
	}
	if err := os.Chmod(opts.DataDir, 0o700); err != nil {
		return fmt.Errorf("restrict data directory %s: %w", opts.DataDir, err)
	}
	if err := provisionHTTPTLS(opts, uid, gid); err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(UnitPath), 0o755); err != nil {
		return fmt.Errorf("create systemd unit directory: %w", err)
	}
	if err := os.WriteFile(UnitPath, []byte(SystemdUnit(opts)), 0o644); err != nil {
		return fmt.Errorf("write systemd unit %s: %w", UnitPath, err)
	}
	if err := os.Chmod(UnitPath, 0o644); err != nil {
		return fmt.Errorf("set systemd unit permissions: %w", err)
	}
	if _, err := runSystemctl(ctx, "daemon-reload"); err != nil {
		return fmt.Errorf("reload systemd units: %w", err)
	}
	if _, err := runSystemctl(ctx, "enable", UnitName); err != nil {
		return fmt.Errorf("enable unit %s: %w", UnitName, err)
	}
	if _, err := runSystemctl(ctx, "restart", UnitName); err != nil {
		return fmt.Errorf("restart unit %s: %w", UnitName, err)
	}
	return nil
}

// provisionHTTPTLS generates the self-signed pair when requested, owned by the
// service account.
func provisionHTTPTLS(opts InstallOptions, uid, gid int) error {
	if !opts.HTTPTLSSelfSigned {
		return nil
	}
	host, _ := os.Hostname()
	plan := PlanSelfSigned(opts.DataDir, host, opts.HTTPAddr, opts.HTTPHosts)
	if err := WriteSelfSigned(plan, time.Now()); err != nil {
		return err
	}
	for _, f := range []string{plan.CertPath, plan.KeyPath} {
		if err := os.Lchown(f, uid, gid); err != nil {
			return fmt.Errorf("chown %s to %s: %w", f, plan.Owner, err)
		}
	}
	return nil
}

// checkHTTPTLSReadable verifies, without changing anything, that the operator's
// TLS files exist and that the service account can read them; the error names
// the chgrp/chmod fix. Self-signed files are generated later and need no check.
func checkHTTPTLSReadable(opts InstallOptions, uid, gid int) error {
	if opts.HTTPTLSSelfSigned {
		return nil
	}
	for _, f := range []string{opts.HTTPTLSCert, opts.HTTPTLSKey} {
		if f == "" {
			continue
		}
		info, err := os.Stat(f)
		if err != nil {
			return fmt.Errorf("http tls file: %w", err)
		}
		st, ok := info.Sys().(*syscall.Stat_t)
		if !ok {
			continue
		}
		if !serviceCanRead(info.Mode(), int(st.Uid), int(st.Gid), uid, gid) {
			return fmt.Errorf("%s is not readable by %s: run `chgrp %s %s && chmod 0640 %s`", f, ServiceUser, ServiceGroup, f, f)
		}
	}
	return nil
}

func uninstallPlatform(ctx context.Context, opts UninstallOptions, log *slog.Logger) error {
	existing, installed, err := existingUnitExecStart()
	if err != nil {
		return err
	}
	if !installed {
		return nil
	}
	if !OwnsUnixCommand(existing, DefaultInstallDir()) {
		return fmt.Errorf("unit %s already exists with a different ExecStart %q; refusing to modify it", UnitPath, existing)
	}
	_, _ = runSystemctl(ctx, "stop", UnitName)
	_, _ = runSystemctl(ctx, "disable", UnitName)
	if err := os.Remove(UnitPath); err != nil && !errors.Is(err, os.ErrNotExist) {
		return fmt.Errorf("remove systemd unit %s: %w", UnitPath, err)
	}
	if _, err := runSystemctl(ctx, "daemon-reload"); err != nil {
		return fmt.Errorf("reload systemd units: %w", err)
	}
	log.Info("stopped and removed unit", "unit", UnitName)
	return nil
}

func serviceStatus(ctx context.Context) (ServiceState, error) {
	if _, err := os.Stat(UnitPath); err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return ServiceState{State: "not installed"}, nil
		}
		return ServiceState{}, fmt.Errorf("stat systemd unit %s: %w", UnitPath, err)
	}
	out, err := exec.CommandContext(ctx, "systemctl", "is-active", UnitName).CombinedOutput()
	text := string(out)
	if err != nil {
		var exitErr *exec.ExitError
		if !errors.As(err, &exitErr) {
			return ServiceState{}, fmt.Errorf("run systemctl is-active: %w", err)
		}
		if strings.TrimSpace(text) == "" {
			return ServiceState{}, fmt.Errorf("systemctl is-active %s: %w", UnitName, err)
		}
	}
	state, running := ParseSystemctlActive(text)
	return ServiceState{Installed: true, Running: running, State: state}, nil
}

// RunService runs the daemon in the foreground on non-Windows systems
// (systemd supervises it directly).
func RunService(run func(context.Context) error, log *slog.Logger) error {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	return run(ctx)
}
