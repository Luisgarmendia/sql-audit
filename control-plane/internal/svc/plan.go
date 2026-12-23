package svc

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"path"
	"runtime"
	"strconv"
	"strings"

	"github.com/sqlaudit/control-plane/internal/config"
)

const (
	// ServiceName is the Windows service / systemd unit identifier.
	ServiceName = "SqlAuditPlatformControl"
	// DisplayName is the human-readable service name.
	DisplayName = "SQL Audit Platform Control Plane"
	// Description describes the control-plane service to the service manager.
	Description = "Runs the SQL Audit Platform control plane: ingest, storage, alarm rules, API and agent factory."

	// DefaultHTTPAddr is the loopback HTTP/API listen address.
	DefaultHTTPAddr = "127.0.0.1:8080"
	// DefaultGRPCAddr is the agent-facing gRPC listen address.
	DefaultGRPCAddr = "0.0.0.0:9443"

	// WindowsDefaultInstallDir is where Windows installs controld.exe.
	WindowsDefaultInstallDir = `C:\Program Files\SQL Audit Platform\platform`
	// WindowsLegacyInstallDir is the pre-reorg Windows install directory, still
	// accepted by the ownership guard so existing installs can upgrade/uninstall.
	WindowsLegacyInstallDir = `C:\Program Files\SQL Audit Platform`
	// WindowsDefaultDataDir holds Windows service state and secrets.
	WindowsDefaultDataDir = `C:\ProgramData\SQL Audit Platform\platform`
	// UnixDefaultInstallDir is where Linux installs the controld binary.
	UnixDefaultInstallDir = "/opt/sql-audit-platform/platform"
	// UnixLegacyInstallDir is the pre-reorg Linux install directory, still
	// accepted by the ownership guard so existing installs can upgrade/uninstall.
	UnixLegacyInstallDir = "/opt/sql-audit-platform"
	// UnixDefaultDataDir holds Linux service state and secrets.
	UnixDefaultDataDir = "/var/lib/sql-audit-platform/platform"

	// UnitName and UnitPath identify the Linux systemd unit.
	UnitName = "sql-audit-platform.service"
	UnitPath = "/etc/systemd/system/" + UnitName
)

// InstallOptions are the resolved settings of install-service.
type InstallOptions struct {
	InstallDir     string
	DataDir        string
	HTTPAddr       string
	GRPCAddr       string
	AgentBinaryDir string
	AdvertiseAddr  string
	HTTPTLSCert    string
	HTTPTLSKey     string
	HTTPHosts      string
	// HTTPTLSSelfSigned generates the HTTPS certificate in the data dir
	// (Linux, testing and internal use); HTTPTLSCert/Key then point at it.
	HTTPTLSSelfSigned bool
}

// UninstallOptions are the settings of uninstall-service.
type UninstallOptions struct {
	DataDir  string
	KeepData bool
}

// DefaultInstallDir returns the platform default install directory.
func DefaultInstallDir() string {
	if runtime.GOOS == "windows" {
		return WindowsDefaultInstallDir
	}
	return UnixDefaultInstallDir
}

// DefaultDataDir returns the platform default data directory.
func DefaultDataDir() string {
	if runtime.GOOS == "windows" {
		return WindowsDefaultDataDir
	}
	return UnixDefaultDataDir
}

func joinWindows(dir, name string) string {
	return strings.TrimRight(dir, `\/`) + `\` + name
}

func joinUnix(dir, name string) string {
	return strings.TrimRight(dir, "/") + "/" + name
}

// WindowsExePath is the installed controld.exe path.
func WindowsExePath(installDir string) string {
	return joinWindows(installDir, "controld.exe")
}

// UnixExePath is the installed controld path.
func UnixExePath(installDir string) string {
	return joinUnix(installDir, "controld")
}

// ServiceFlags is the argument list shared by the Windows binPath and the
// systemd ExecStart: `service --data-dir ...`.
func ServiceFlags(opts InstallOptions) []string {
	flags := []string{
		"service",
		"--data-dir", opts.DataDir,
		"--http-addr", opts.HTTPAddr,
		"--grpc-addr", opts.GRPCAddr,
		"--agent-binary-dir", opts.AgentBinaryDir,
		"--advertise-addr", opts.AdvertiseAddr,
	}
	if opts.HTTPTLSCert != "" || opts.HTTPTLSKey != "" {
		flags = append(flags, "--http-tls-cert", opts.HTTPTLSCert, "--http-tls-key", opts.HTTPTLSKey)
	}
	if opts.HTTPHosts != "" {
		flags = append(flags, "--http-hosts", opts.HTTPHosts)
	}
	return flags
}

// WindowsBinPath builds the SCM binPath: the quoted executable followed by the
// service flags, with the directory-valued flags quoted.
func WindowsBinPath(opts InstallOptions) string {
	dataDir := strings.TrimRight(opts.DataDir, `\/`)
	agentDir := strings.TrimRight(opts.AgentBinaryDir, `\/`)
	binPath := fmt.Sprintf(`"%s" service --data-dir "%s" --http-addr %s --grpc-addr %s --agent-binary-dir "%s" --advertise-addr %s`,
		WindowsExePath(opts.InstallDir), dataDir, opts.HTTPAddr, opts.GRPCAddr, agentDir, opts.AdvertiseAddr)
	if opts.HTTPTLSCert != "" || opts.HTTPTLSKey != "" {
		binPath += fmt.Sprintf(` --http-tls-cert "%s" --http-tls-key "%s"`, opts.HTTPTLSCert, opts.HTTPTLSKey)
	}
	if opts.HTTPHosts != "" {
		binPath += fmt.Sprintf(` --http-hosts %s`, opts.HTTPHosts)
	}
	return binPath
}

// SCreateArgs is the sc.exe create argument list. `binPath=` and its value are
// separate arguments, as sc.exe requires.
func SCreateArgs(opts InstallOptions) []string {
	return []string{
		"create", ServiceName,
		"binPath=", WindowsBinPath(opts),
		"start=", "auto",
		"DisplayName=", DisplayName,
	}
}

// ICACLSArgs restricts dir to SYSTEM and Administrators, removing inheritance.
// Well-known SIDs keep it working on localized Windows.
func ICACLSArgs(dir string) []string {
	return []string{
		strings.TrimRight(dir, `\/`),
		"/inheritance:r",
		"/grant:r", "*S-1-5-18:(OI)(CI)F",
		"/grant:r", "*S-1-5-32-544:(OI)(CI)F",
	}
}

// FirewallRuleNameForPort names the inbound firewall rule for the gRPC port.
func FirewallRuleNameForPort(port string) string {
	return fmt.Sprintf("SQL Audit Platform agents (gRPC %s)", port)
}

// FirewallRuleName extracts the gRPC port from grpcAddr and names its rule.
func FirewallRuleName(grpcAddr string) (string, error) {
	port, err := ParseGRPCPort(grpcAddr)
	if err != nil {
		return "", err
	}
	return FirewallRuleNameForPort(port), nil
}

// FirewallAddArgs returns the netsh arguments that add the inbound gRPC rule.
func FirewallAddArgs(port string) []string {
	return []string{
		"advfirewall", "firewall", "add", "rule",
		"name=" + FirewallRuleNameForPort(port),
		"dir=in", "action=allow", "protocol=TCP", "localport=" + port, "enable=yes",
	}
}

// FirewallDeleteArgs returns the netsh arguments that remove the gRPC rule.
func FirewallDeleteArgs(port string) []string {
	return []string{
		"advfirewall", "firewall", "delete", "rule",
		"name=" + FirewallRuleNameForPort(port),
	}
}

// ParseGRPCPort returns the port of a host:port gRPC listen address.
func ParseGRPCPort(grpcAddr string) (string, error) {
	_, port, err := net.SplitHostPort(grpcAddr)
	if err != nil {
		return "", fmt.Errorf("grpc listen address %q must be host:port: %w", grpcAddr, err)
	}
	p, err := strconv.Atoi(port)
	if err != nil || p < 1 || p > 65535 {
		return "", fmt.Errorf("grpc listen address %q must include a port between 1 and 65535", grpcAddr)
	}
	return port, nil
}

func systemdArg(s string) string {
	if s != "" && !strings.ContainsAny(s, " \t\n\r\"'\\") {
		return s
	}
	replacer := strings.NewReplacer(`\`, `\\`, `"`, `\"`)
	return `"` + replacer.Replace(s) + `"`
}

// SystemdUnit builds the /etc/systemd/system unit file for Linux.
func SystemdUnit(opts InstallOptions) string {
	flags := ServiceFlags(opts)
	args := make([]string, 0, len(flags)+1)
	args = append(args, systemdArg(UnixExePath(opts.InstallDir)))
	for i := 0; i < len(flags); i++ {
		f := flags[i]
		if strings.HasPrefix(f, "--") && i+1 < len(flags) {
			args = append(args, f, systemdArg(flags[i+1]))
			i++
			continue
		}
		args = append(args, systemdArg(f))
	}
	return "[Unit]\n" +
		"Description=" + DisplayName + "\n" +
		"After=network-online.target\n" +
		"Wants=network-online.target\n" +
		"\n" +
		"[Service]\n" +
		"Type=simple\n" +
		systemdServiceSecurity(opts) +
		"ExecStart=" + strings.Join(args, " ") + "\n" +
		"Restart=always\n" +
		"\n" +
		"[Install]\n" +
		"WantedBy=multi-user.target\n"
}

// ParseUnitExecStart returns the ExecStart= command line of a unit file.
func ParseUnitExecStart(unit string) string {
	for _, line := range strings.Split(unit, "\n") {
		if strings.HasPrefix(line, "ExecStart=") {
			return strings.TrimSpace(strings.TrimPrefix(line, "ExecStart="))
		}
	}
	return ""
}

func firstCommandToken(command string) (string, string, bool) {
	command = strings.TrimSpace(command)
	if command == "" {
		return "", "", false
	}
	if command[0] == '"' || command[0] == '\'' {
		quote := command[0]
		for i := 1; i < len(command); i++ {
			if command[i] == quote {
				rest := command[i+1:]
				if rest != "" && rest[0] != ' ' && rest[0] != '\t' && rest[0] != '\r' && rest[0] != '\n' {
					return "", "", false
				}
				return command[1:i], rest, true
			}
		}
		return "", "", false
	}
	end := len(command)
	for i := 0; i < len(command); i++ {
		switch command[i] {
		case ' ', '\t', '\r', '\n':
			end = i
			i = len(command)
		}
	}
	exe := command[:end]
	rest := command[end:]
	return exe, rest, true
}

func normalizeWindowsPath(p string) string {
	p = strings.ReplaceAll(p, "/", `\`)
	p = strings.TrimRight(p, `\`)
	return strings.ToLower(p)
}

// OwnsWindowsCommand reports whether command starts our controld.exe inside
// installDir or the legacy Windows install directory. Case-insensitive;
// anything else is foreign and must not be stopped or deleted.
func OwnsWindowsCommand(command, installDir string) bool {
	exe, _, ok := firstCommandToken(command)
	if !ok {
		return false
	}
	got := normalizeWindowsPath(exe)
	for _, dir := range []string{installDir, WindowsLegacyInstallDir} {
		if got == normalizeWindowsPath(dir)+`\controld.exe` {
			return true
		}
	}
	return false
}

// OwnsUnixCommand reports whether command starts our controld binary inside
// installDir or the legacy Unix install directory.
func OwnsUnixCommand(command, installDir string) bool {
	exe, _, ok := firstCommandToken(command)
	if !ok {
		return false
	}
	cleanExe := path.Clean(exe)
	for _, dir := range []string{installDir, UnixLegacyInstallDir} {
		if cleanExe == path.Clean(path.Join(dir, "controld")) {
			return true
		}
	}
	return false
}

// ServiceState is a parsed service-manager state.
type ServiceState struct {
	Installed bool
	Running   bool
	State     string
}

var serviceStateNames = map[int]string{
	1: "stopped",
	2: "start_pending",
	3: "stop_pending",
	4: "running",
	5: "continue_pending",
	6: "pause_pending",
	7: "paused",
}

func parseSCStateLine(line string) (ServiceState, bool) {
	idx := strings.Index(line, ":")
	if idx < 0 {
		return ServiceState{}, false
	}
	fields := strings.Fields(line[idx+1:])
	if len(fields) == 0 {
		return ServiceState{}, false
	}
	code, err := strconv.Atoi(fields[0])
	name, ok := serviceStateNames[code]
	if err != nil || !ok {
		return ServiceState{}, false
	}
	return ServiceState{Installed: true, Running: code == 4, State: name}, true
}

// ParseSCQueryState parses `sc.exe query` output into a ServiceState. It
// accepts the English STATE label and falls back to the numeric state code so
// localized Windows output still parses.
func ParseSCQueryState(output string) ServiceState {
	lines := strings.Split(output, "\n")
	for _, line := range lines {
		if strings.Contains(strings.ToUpper(line), "STATE") {
			if st, ok := parseSCStateLine(line); ok {
				return st
			}
		}
	}
	for _, line := range lines {
		if st, ok := parseSCStateLine(line); ok {
			return st
		}
	}
	return ServiceState{State: "not installed"}
}

// ParseSystemctlActive parses `systemctl is-active` output.
func ParseSystemctlActive(output string) (state string, running bool) {
	for _, line := range strings.Split(output, "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		fields := strings.Fields(line)
		state = strings.ToLower(fields[0])
		return state, state == "active"
	}
	return "unknown", false
}

// HTTPStatusIsUp reports whether /api/session answered like a running
// control plane: 401 (token required) or 200.
func HTTPStatusIsUp(status int) bool {
	return status == 401 || status == 200
}

// ParseFlagValue extracts the value following flagName from a service command
// line (Windows binPath or systemd ExecStart), honoring quoted values.
func ParseFlagValue(command, flagName string) string {
	args := splitCommandLine(command)
	for i := 0; i+1 < len(args); i++ {
		if args[i] == flagName {
			return args[i+1]
		}
	}
	return ""
}

func splitCommandLine(command string) []string {
	var (
		args     []string
		b        strings.Builder
		inQuote  bool
		quote    byte
		hasToken bool
	)
	flush := func() {
		if hasToken {
			args = append(args, b.String())
			b.Reset()
			hasToken = false
		}
	}
	for i := 0; i < len(command); i++ {
		c := command[i]
		if inQuote {
			if c == quote {
				inQuote = false
				continue
			}
			if c == '\\' && quote == '"' && i+1 < len(command) && (command[i+1] == '"' || command[i+1] == '\\') {
				i++
				b.WriteByte(command[i])
				hasToken = true
				continue
			}
			b.WriteByte(c)
			hasToken = true
			continue
		}
		switch c {
		case ' ', '\t', '\r', '\n':
			flush()
		case '"', '\'':
			inQuote = true
			quote = c
			hasToken = true
		default:
			b.WriteByte(c)
			hasToken = true
		}
	}
	flush()
	return args
}

// validateInstallOptions checks the resolved install settings.
func validateInstallOptions(opts InstallOptions) error {
	if strings.TrimSpace(opts.InstallDir) == "" {
		return errors.New("install directory must not be empty")
	}
	if strings.TrimSpace(opts.DataDir) == "" {
		return errors.New("data directory must not be empty")
	}
	if strings.TrimSpace(opts.AgentBinaryDir) == "" {
		return errors.New("agent binary directory must not be empty")
	}
	if err := config.ValidateHTTPConfig(opts.HTTPAddr, opts.HTTPTLSCert, opts.HTTPTLSKey); err != nil {
		return err
	}
	if _, err := config.ParseHTTPHosts(opts.HTTPHosts); err != nil {
		return err
	}
	if _, err := ParseGRPCPort(opts.GRPCAddr); err != nil {
		return err
	}
	if err := config.ValidateAdvertiseAddr(opts.AdvertiseAddr); err != nil {
		return err
	}
	return nil
}

type usageError struct {
	command string
	usage   string
}

func (e *usageError) Error() string        { return "usage of " + e.command + ":\n" + e.usage }
func (e *usageError) Is(target error) bool { return target == flag.ErrHelp }

func flagSetUsage(fs *flag.FlagSet, command string) error {
	var b strings.Builder
	fs.SetOutput(&b)
	fs.PrintDefaults()
	return &usageError{command: command, usage: b.String()}
}

// resolveInstallOptions parses install-service flags and fills the platform
// defaults. hostname and windows are injected for deterministic tests.
func resolveInstallOptions(args []string, hostname string, windows bool) (InstallOptions, error) {
	opts := InstallOptions{
		HTTPAddr: DefaultHTTPAddr,
		GRPCAddr: DefaultGRPCAddr,
	}
	if windows {
		opts.InstallDir = WindowsDefaultInstallDir
		opts.DataDir = WindowsDefaultDataDir
	} else {
		opts.InstallDir = UnixDefaultInstallDir
		opts.DataDir = UnixDefaultDataDir
	}
	fs := flag.NewFlagSet("install-service", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&opts.InstallDir, "install-dir", opts.InstallDir, "install directory for controld")
	fs.StringVar(&opts.DataDir, "data-dir", opts.DataDir, "data directory for the CA, secrets and database")
	fs.StringVar(&opts.HTTPAddr, "http-addr", opts.HTTPAddr, "HTTP/API listen address; non-loopback requires --http-tls-cert/--http-tls-key")
	fs.StringVar(&opts.HTTPTLSCert, "http-tls-cert", "", "PEM certificate for HTTPS on the HTTP API; requires --http-tls-key")
	fs.StringVar(&opts.HTTPTLSKey, "http-tls-key", "", "PEM private key for HTTPS on the HTTP API; requires --http-tls-cert")
	fs.BoolVar(&opts.HTTPTLSSelfSigned, "http-tls-self-signed", false, "Linux only: generate a self-signed HTTPS certificate in the data dir (testing/internal use; --http-hosts adds its names)")
	fs.StringVar(&opts.HTTPHosts, "http-hosts", "", "comma-separated additional Host header names/IPs allowed for the HTTP API")
	fs.StringVar(&opts.GRPCAddr, "grpc-addr", opts.GRPCAddr, "agent-facing gRPC listen address")
	fs.StringVar(&opts.AgentBinaryDir, "agent-binary-dir", "", "directory with prebuilt agent binaries (default <data-dir>/agent-bin)")
	fs.StringVar(&opts.AdvertiseAddr, "advertise-addr", "", "https://host:port agents dial (default derived from the hostname and gRPC port)")
	if err := fs.Parse(args); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			return InstallOptions{}, flagSetUsage(fs, "install-service")
		}
		return InstallOptions{}, fmt.Errorf("parse flags: %w", err)
	}
	if opts.HTTPTLSSelfSigned {
		if windows {
			return InstallOptions{}, errors.New("--http-tls-self-signed is supported on Linux only")
		}
		if opts.HTTPTLSCert != "" || opts.HTTPTLSKey != "" {
			return InstallOptions{}, errors.New("--http-tls-self-signed cannot be combined with --http-tls-cert/--http-tls-key")
		}
		plan := PlanSelfSigned(opts.DataDir, hostname, opts.HTTPAddr, opts.HTTPHosts)
		opts.HTTPTLSCert, opts.HTTPTLSKey = plan.CertPath, plan.KeyPath
	}
	hosts, err := config.ParseHTTPHosts(opts.HTTPHosts)
	if err != nil {
		return InstallOptions{}, err
	}
	opts.HTTPHosts = strings.Join(hosts, ",")
	if opts.AgentBinaryDir == "" {
		if windows {
			opts.AgentBinaryDir = joinWindows(opts.DataDir, "agent-bin")
		} else {
			opts.AgentBinaryDir = joinUnix(opts.DataDir, "agent-bin")
		}
	}
	if opts.AdvertiseAddr == "" {
		port, err := ParseGRPCPort(opts.GRPCAddr)
		if err != nil {
			return InstallOptions{}, err
		}
		host := hostname
		if host == "" {
			host = "localhost"
		}
		opts.AdvertiseAddr = "https://" + net.JoinHostPort(host, port)
	}
	if err := validateInstallOptions(opts); err != nil {
		return InstallOptions{}, err
	}
	return opts, nil
}
