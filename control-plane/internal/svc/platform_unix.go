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
	"path/filepath"
	"strings"
	"syscall"
)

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
	if err := os.MkdirAll(opts.DataDir, 0o700); err != nil {
		return fmt.Errorf("create data directory %s: %w", opts.DataDir, err)
	}
	if err := os.Chmod(opts.DataDir, 0o700); err != nil {
		return fmt.Errorf("restrict data directory %s: %w", opts.DataDir, err)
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
