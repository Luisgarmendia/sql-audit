//go:build windows

package svc

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"os/exec"
	"strings"
	"time"

	"golang.org/x/sys/windows"
	winsvc "golang.org/x/sys/windows/svc"
	"golang.org/x/sys/windows/svc/mgr"
)

func isWindows() bool { return true }

func isElevated() bool {
	return windows.GetCurrentProcessToken().IsElevated()
}

func requirePrivileges() error {
	if isElevated() {
		return nil
	}
	return errors.New("this command requires administrator privileges: run this command from an elevated prompt (Run as administrator)")
}

func runCommand(ctx context.Context, name string, args ...string) (string, error) {
	out, err := exec.CommandContext(ctx, name, args...).CombinedOutput()
	text := strings.TrimSpace(string(out))
	if err != nil {
		if text != "" {
			return text, fmt.Errorf("%s failed: %w: %s", name, err, text)
		}
		return text, fmt.Errorf("%s failed: %w", name, err)
	}
	return text, nil
}

func existingServiceCommand() (string, bool, error) {
	m, err := mgr.Connect()
	if err != nil {
		return "", false, fmt.Errorf("connect to service control manager: %w", err)
	}
	defer func() { _ = m.Disconnect() }()
	s, err := m.OpenService(ServiceName)
	if err != nil {
		if errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
			return "", false, nil
		}
		return "", false, fmt.Errorf("open service %s: %w", ServiceName, err)
	}
	defer func() { _ = s.Close() }()
	cfg, err := s.Config()
	if err != nil {
		return "", false, fmt.Errorf("read service %s configuration: %w", ServiceName, err)
	}
	return cfg.BinaryPathName, true, nil
}

func stopAndDeleteService(ctx context.Context) error {
	m, err := mgr.Connect()
	if err != nil {
		return fmt.Errorf("connect to service control manager: %w", err)
	}
	s, err := m.OpenService(ServiceName)
	if err != nil {
		_ = m.Disconnect()
		if errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
			return nil
		}
		return fmt.Errorf("open service %s: %w", ServiceName, err)
	}

	st, err := s.Query()
	if err != nil {
		_ = s.Close()
		_ = m.Disconnect()
		return fmt.Errorf("query service %s: %w", ServiceName, err)
	}
	if st.State != winsvc.Stopped {
		if st.State != winsvc.StopPending {
			if _, err := s.Control(winsvc.Stop); err != nil && !errors.Is(err, windows.ERROR_SERVICE_NOT_ACTIVE) {
				_ = s.Close()
				_ = m.Disconnect()
				return fmt.Errorf("stop service %s: %w", ServiceName, err)
			}
		}
		if err := waitForServiceState(ctx, s, winsvc.Stopped, 30*time.Second); err != nil {
			_ = s.Close()
			_ = m.Disconnect()
			return err
		}
	}
	if err := s.Delete(); err != nil && !errors.Is(err, windows.ERROR_SERVICE_MARKED_FOR_DELETE) {
		_ = s.Close()
		_ = m.Disconnect()
		return fmt.Errorf("delete service %s: %w", ServiceName, err)
	}
	_ = s.Close()
	_ = m.Disconnect()

	deadline := time.Now().Add(30 * time.Second)
	for {
		m2, err := mgr.Connect()
		if err != nil {
			return fmt.Errorf("connect to service control manager: %w", err)
		}
		s2, err := m2.OpenService(ServiceName)
		if err == nil {
			_ = s2.Close()
			_ = m2.Disconnect()
		} else {
			_ = m2.Disconnect()
			if errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
				return nil
			}
			if !errors.Is(err, windows.ERROR_SERVICE_MARKED_FOR_DELETE) {
				return fmt.Errorf("open service %s: %w", ServiceName, err)
			}
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("service %s is still marked for deletion; close tools that hold it open (services.msc) and retry", ServiceName)
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("wait for service %s removal: %w", ServiceName, ctx.Err())
		case <-time.After(300 * time.Millisecond):
		}
	}
}

func waitForServiceState(ctx context.Context, s *mgr.Service, want winsvc.State, timeout time.Duration) error {
	deadline := time.Now().Add(timeout)
	for {
		st, err := s.Query()
		if err != nil {
			return fmt.Errorf("query service %s: %w", ServiceName, err)
		}
		if st.State == want {
			return nil
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("service %s did not reach %v within %s", ServiceName, want, timeout)
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("wait for service %s state: %w", ServiceName, ctx.Err())
		case <-time.After(300 * time.Millisecond):
		}
	}
}

func configureAndStartService() error {
	m, err := mgr.Connect()
	if err != nil {
		return fmt.Errorf("connect to service control manager: %w", err)
	}
	defer func() { _ = m.Disconnect() }()
	s, err := m.OpenService(ServiceName)
	if err != nil {
		return fmt.Errorf("open service %s: %w", ServiceName, err)
	}
	defer func() { _ = s.Close() }()

	cfg, err := s.Config()
	if err != nil {
		return fmt.Errorf("read service %s configuration: %w", ServiceName, err)
	}
	cfg.Description = Description
	cfg.StartType = mgr.StartAutomatic
	if err := s.UpdateConfig(cfg); err != nil {
		return fmt.Errorf("set service description: %w", err)
	}
	actions := []mgr.RecoveryAction{
		{Type: mgr.ServiceRestart, Delay: 60 * time.Second},
		{Type: mgr.ServiceRestart, Delay: 60 * time.Second},
		{Type: mgr.ServiceRestart, Delay: 60 * time.Second},
	}
	if err := s.SetRecoveryActions(actions, 24*60*60); err != nil {
		return fmt.Errorf("set service recovery actions: %w", err)
	}
	if err := s.SetRecoveryActionsOnNonCrashFailures(true); err != nil {
		return fmt.Errorf("enable service recovery on non-crash failures: %w", err)
	}
	if err := s.Start(); err != nil && !errors.Is(err, windows.ERROR_SERVICE_ALREADY_RUNNING) {
		return fmt.Errorf("start service %s: %w", ServiceName, err)
	}
	return nil
}

func installPlatform(ctx context.Context, opts InstallOptions, log *slog.Logger) error {
	existing, installed, err := existingServiceCommand()
	if err != nil {
		return err
	}
	if installed && !OwnsWindowsCommand(existing, opts.InstallDir) {
		return fmt.Errorf("service %s already exists with a different binary path %q; refusing to modify it", ServiceName, existing)
	}
	if installed {
		if err := stopAndDeleteService(ctx); err != nil {
			return err
		}
		log.Info("stopped and removed existing service", "service", ServiceName)
	}

	if err := os.MkdirAll(opts.InstallDir, 0o755); err != nil {
		return fmt.Errorf("create install directory %s: %w", opts.InstallDir, err)
	}
	if err := copySelfTo(WindowsExePath(opts.InstallDir), 0o755); err != nil {
		return fmt.Errorf("install controld.exe: %w", err)
	}
	if err := os.MkdirAll(opts.DataDir, 0o700); err != nil {
		return fmt.Errorf("create data directory %s: %w", opts.DataDir, err)
	}
	if _, err := runCommand(ctx, "icacls.exe", ICACLSArgs(opts.DataDir)...); err != nil {
		return fmt.Errorf("restrict data directory ACL: %w", err)
	}
	if _, err := runCommand(ctx, "sc.exe", SCreateArgs(opts)...); err != nil {
		return fmt.Errorf("create service %s: %w", ServiceName, err)
	}
	if err := configureAndStartService(); err != nil {
		return err
	}

	port, err := ParseGRPCPort(opts.GRPCAddr)
	if err != nil {
		return err
	}
	rule := FirewallRuleNameForPort(port)
	if _, err := runCommand(ctx, "netsh.exe", FirewallAddArgs(port)...); err != nil {
		log.Warn("firewall rule not added", "rule", rule, "error", err)
		fmt.Printf("Firewall rule %q: failed (%v)\n", rule, err)
	} else {
		fmt.Printf("Firewall rule %q: added\n", rule)
	}
	return nil
}

func uninstallPlatform(ctx context.Context, opts UninstallOptions, log *slog.Logger) error {
	existing, installed, err := existingServiceCommand()
	if err != nil {
		return err
	}
	port := "9443"
	if installed {
		if !OwnsWindowsCommand(existing, DefaultInstallDir()) {
			return fmt.Errorf("service %s already exists with a different binary path %q; refusing to modify it", ServiceName, existing)
		}
		if grpcAddr := ParseFlagValue(existing, "--grpc-addr"); grpcAddr != "" {
			if p, err := ParseGRPCPort(grpcAddr); err == nil {
				port = p
			}
		}
		if err := stopAndDeleteService(ctx); err != nil {
			return err
		}
		log.Info("stopped and removed service", "service", ServiceName)
	}
	rule := FirewallRuleNameForPort(port)
	if _, err := runCommand(ctx, "netsh.exe", FirewallDeleteArgs(port)...); err != nil {
		log.Warn("firewall rule not removed", "rule", rule, "error", err)
		fmt.Printf("Firewall rule %q: not removed (%v)\n", rule, err)
	} else {
		fmt.Printf("Firewall rule %q: removed\n", rule)
	}
	return nil
}

func serviceStatus(ctx context.Context) (ServiceState, error) {
	out, err := exec.CommandContext(ctx, "sc.exe", "query", ServiceName).CombinedOutput()
	text := string(out)
	if err != nil {
		if strings.Contains(text, "1060") || strings.Contains(strings.ToLower(text), "does not exist") {
			return ServiceState{State: "not installed"}, nil
		}
		return ServiceState{}, fmt.Errorf("query service %s: %w: %s", ServiceName, err, strings.TrimSpace(text))
	}
	st := ParseSCQueryState(text)
	if !st.Installed {
		return ServiceState{}, fmt.Errorf("parse sc query output for %s: %s", ServiceName, strings.TrimSpace(text))
	}
	return st, nil
}

// RunService is the Windows SCM entry point. It returns the console error
// when the process was not started by the Service Control Manager.
func RunService(run func(context.Context) error, log *slog.Logger) error {
	err := winsvc.Run(ServiceName, &serviceHandler{run: run, log: log})
	if err != nil {
		if errors.Is(err, windows.ERROR_FAILED_SERVICE_CONTROLLER_CONNECT) {
			return errors.New("this is the service entry point for the Windows Service Control Manager and cannot run from a console; run controld in the foreground or use controld install-service")
		}
		return fmt.Errorf("run service %s: %w", ServiceName, err)
	}
	return nil
}

type serviceHandler struct {
	run func(context.Context) error
	log *slog.Logger
}

func (h *serviceHandler) Execute(_ []string, requests <-chan winsvc.ChangeRequest, status chan<- winsvc.Status) (bool, uint32) {
	status <- winsvc.Status{State: winsvc.StartPending, WaitHint: 30000}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	errC := make(chan error, 1)
	go func() { errC <- h.run(ctx) }()
	status <- winsvc.Status{State: winsvc.Running, Accepts: winsvc.AcceptStop | winsvc.AcceptShutdown}

	for {
		select {
		case err := <-errC:
			cancel()
			if err != nil {
				h.log.Error("service stopped with an error", "error", err)
				status <- winsvc.Status{State: winsvc.Stopped}
				return true, 1
			}
			status <- winsvc.Status{State: winsvc.Stopped}
			return false, 0
		case req := <-requests:
			switch req.Cmd {
			case winsvc.Interrogate:
				status <- req.CurrentStatus
			case winsvc.Stop, winsvc.Shutdown:
				status <- winsvc.Status{State: winsvc.StopPending, WaitHint: 30000}
				cancel()
				err := <-errC
				if err != nil {
					h.log.Error("service stop failed", "error", err)
					status <- winsvc.Status{State: winsvc.Stopped}
					return true, 1
				}
				status <- winsvc.Status{State: winsvc.Stopped}
				return false, 0
			}
		}
	}
}
