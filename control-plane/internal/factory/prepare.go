package factory

import (
	"archive/zip"
	"context"
	"errors"
	"fmt"
	"io"
	"net/url"
	"strconv"
	"strings"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	defaultAgentBinaryName = "agent-bin"
	defaultBufferPath      = "audit-buffer.dat"
)

// Options configures agent bundle generation. GRPCAdvertiseAddr must be an
// https://host:port endpoint; AgentBinary is the embedded agent executable
// and AgentBinaryName its file name inside the bundle (default "agent-bin").
type Options struct {
	GRPCAdvertiseAddr string
	AgentBinary       []byte
	AgentBinaryName   string
}

// BundleInfo describes a generated agent bundle.
type BundleInfo struct {
	InstanceID string
	Files      []string
}

var reservedBundleNames = map[string]bool{
	"client.crt":          true,
	"client.key":          true,
	"ca.crt":              true,
	"agent-flags.txt":     true,
	"install-systemd.sh":  true,
	"install-windows.ps1": true,
	"readme.txt":          true,
	defaultBufferPath:     true,
}

type agentConfig struct {
	advertiseAddr string
	tlsDomain     string
	binaryName    string
	binary        []byte
}

// PrepareAgent loads instanceID, mints its client certificate with identity =
// instance id and writes a ready-to-install ZIP bundle to w.
func PrepareAgent(ctx context.Context, st *store.Store, authority *ca.CA, opts Options, instanceID string, w io.Writer) (BundleInfo, error) {
	if authority == nil {
		return BundleInfo{}, errors.New("prepare agent: CA is required")
	}
	if w == nil {
		return BundleInfo{}, errors.New("prepare agent: output writer is required")
	}
	cfg, err := validateOptions(opts)
	if err != nil {
		return BundleInfo{}, err
	}
	inst, err := st.GetInstance(ctx, instanceID)
	if err != nil {
		return BundleInfo{}, fmt.Errorf("prepare agent for instance %q: %w", instanceID, err)
	}
	// The CA validates the certificate identity (empty ids, control
	// characters and path separators are refused); surface its error.
	certPEM, keyPEM, err := authority.IssueClientCert(inst.ID)
	if err != nil {
		return BundleInfo{}, fmt.Errorf("issue client certificate for instance %q: %w", inst.ID, err)
	}
	defer clear(keyPEM)
	// Some identities the CA accepts are still unsafe inside installer
	// scripts or file names; refuse those too before emitting anything.
	if err := validateID(inst.ID); err != nil {
		return BundleInfo{}, fmt.Errorf("prepare agent for instance %q: %w", inst.ID, err)
	}

	flagsLine := fmt.Sprintf(
		"--controld-addr %s --instance-id %s --tls-cert client.crt --tls-key client.key --tls-ca ca.crt --tls-domain %s --buffer-path %s",
		cfg.advertiseAddr, inst.ID, cfg.tlsDomain, defaultBufferPath)

	entries := []struct {
		name string
		data []byte
	}{
		{cfg.binaryName, cfg.binary},
		{"client.crt", certPEM},
		{"client.key", keyPEM},
		{"ca.crt", authority.CertPEM()},
		{"agent-flags.txt", []byte(flagsLine + "\n")},
		{"install-systemd.sh", []byte(systemdInstallScript(cfg, inst.ID, flagsLine))},
		{"install-windows.ps1", []byte(windowsInstallScript(cfg, inst.ID))},
		{"README.txt", []byte(readmeText(cfg, inst.ID, flagsLine))},
	}

	zw := zip.NewWriter(w)
	files := make([]string, 0, len(entries))
	for _, e := range entries {
		fw, err := zw.CreateHeader(&zip.FileHeader{Name: e.name, Method: zip.Deflate})
		if err != nil {
			_ = zw.Close()
			return BundleInfo{}, fmt.Errorf("write bundle entry %s: %w", e.name, err)
		}
		if _, err := fw.Write(e.data); err != nil {
			_ = zw.Close()
			return BundleInfo{}, fmt.Errorf("write bundle entry %s: %w", e.name, err)
		}
		files = append(files, e.name)
	}
	if err := zw.Close(); err != nil {
		return BundleInfo{}, fmt.Errorf("finish agent bundle: %w", err)
	}
	return BundleInfo{InstanceID: inst.ID, Files: files}, nil
}

func validateOptions(opts Options) (agentConfig, error) {
	addr := strings.TrimSpace(opts.GRPCAdvertiseAddr)
	if !strings.HasPrefix(addr, "https://") {
		return agentConfig{}, errors.New("grpc advertise address must start with https://")
	}
	u, err := url.Parse(addr)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" {
		return agentConfig{}, errors.New("grpc advertise address must be a valid https://host:port URL")
	}
	if u.User != nil || (u.Path != "" && u.Path != "/") || u.RawQuery != "" || u.Fragment != "" {
		return agentConfig{}, errors.New("grpc advertise address must be https://host:port without path or query")
	}
	if port, err := strconv.Atoi(u.Port()); err != nil || port < 1 || port > 65535 {
		return agentConfig{}, errors.New("grpc advertise address port must be between 1 and 65535")
	}
	host := u.Hostname()
	if strings.IndexFunc(host, func(r rune) bool {
		return r <= ' ' || strings.ContainsRune("\"'`\\;$|&<>", r)
	}) >= 0 {
		return agentConfig{}, errors.New("grpc advertise address contains an unsafe host")
	}
	name := strings.TrimSpace(opts.AgentBinaryName)
	if name == "" {
		name = defaultAgentBinaryName
	}
	if err := validateBinaryName(name); err != nil {
		return agentConfig{}, err
	}
	if len(opts.AgentBinary) == 0 {
		return agentConfig{}, errors.New("agent binary must not be empty")
	}
	return agentConfig{
		advertiseAddr: addr,
		tlsDomain:     host,
		binaryName:    name,
		binary:        opts.AgentBinary,
	}, nil
}

func validateBinaryName(name string) error {
	if name == "" || name == "." || name == ".." {
		return fmt.Errorf("agent binary name %q is not a plain file name", name)
	}
	if len(name) > 128 {
		return errors.New("agent binary name is too long")
	}
	for _, r := range name {
		isAlnum := (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9')
		if !isAlnum && r != '-' && r != '_' && r != '.' {
			return fmt.Errorf("agent binary name %q contains unsafe characters", name)
		}
	}
	if reservedBundleNames[strings.ToLower(name)] {
		return fmt.Errorf("agent binary name %q collides with a bundle file", name)
	}
	return nil
}

func posixQuote(s string) string {
	return "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
}

func readmeText(cfg agentConfig, instanceID, flagsLine string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "SQL Audit Agent - instance %s\n", instanceID)
	b.WriteString("========================================\n\n")
	b.WriteString("Bundle contents\n")
	fmt.Fprintf(&b, "  %-20s agent executable\n", cfg.binaryName)
	fmt.Fprintf(&b, "  %-20s mTLS client certificate (agent identity: %s)\n", "client.crt", instanceID)
	fmt.Fprintf(&b, "  %-20s mTLS client private key (keep secret; mode 0600)\n", "client.key")
	fmt.Fprintf(&b, "  %-20s internal CA certificate the agent trusts\n", "ca.crt")
	fmt.Fprintf(&b, "  %-20s exact agent command-line flags\n", "agent-flags.txt")
	fmt.Fprintf(&b, "  %-20s Linux systemd service installer (run as root)\n", "install-systemd.sh")
	fmt.Fprintf(&b, "  %-20s Windows service installer (run elevated)\n", "install-windows.ps1")
	b.WriteString("\nAgent flags\n  ")
	b.WriteString(flagsLine)
	b.WriteString("\n\nEndpoint: ")
	b.WriteString(cfg.advertiseAddr)
	b.WriteString("\n\nInstall\n")
	b.WriteString("  Linux:   sh install-systemd.sh\n")
	b.WriteString("  Windows: powershell -ExecutionPolicy Bypass -File install-windows.ps1\n")
	b.WriteString("\nThe ZIP format does not preserve POSIX file modes. The installers copy\n")
	b.WriteString("client.key with mode 0600 on Linux and restrict it to SYSTEM and\n")
	b.WriteString("Administrators on Windows; do not loosen those permissions.\n")
	return b.String()
}

func systemdInstallScript(cfg agentConfig, instanceID, flagsLine string) string {
	binaryName := cfg.binaryName
	installDir := "/opt/sqlaudit-agent"
	serviceName := "sqlaudit-agent"
	var b strings.Builder
	b.WriteString("#!/bin/sh\n")
	b.WriteString("# Installs the SQL Audit agent as a systemd service.\n")
	b.WriteString("# Run as root from the extracted bundle directory.\n")
	b.WriteString("set -eu\n\n")
	b.WriteString("BUNDLE_DIR=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\n")
	b.WriteString("SERVICE_USER=sqlaudit\n")
	b.WriteString("SERVICE_NAME=" + serviceName + "\n")
	b.WriteString("INSTALL_DIR=" + installDir + "\n")
	b.WriteString("BINARY_NAME=" + posixQuote(binaryName) + "\n\n")
	b.WriteString("if [ \"$(id -u)\" -ne 0 ]; then\n")
	b.WriteString("    echo \"install-systemd.sh must run as root\" >&2\n")
	b.WriteString("    exit 1\n")
	b.WriteString("fi\n\n")
	b.WriteString("if ! id -u \"$SERVICE_USER\" >/dev/null 2>&1; then\n")
	b.WriteString("    useradd --system --home-dir \"$INSTALL_DIR\" --shell /usr/sbin/nologin \"$SERVICE_USER\"\n")
	b.WriteString("fi\n\n")
	b.WriteString("mkdir -p \"$INSTALL_DIR\"\n")
	b.WriteString("install -m 0755 -o root -g root \"$BUNDLE_DIR/$BINARY_NAME\" \"$INSTALL_DIR/$BINARY_NAME\"\n")
	b.WriteString("install -m 0644 -o root -g root \"$BUNDLE_DIR/client.crt\" \"$INSTALL_DIR/client.crt\"\n")
	b.WriteString("install -m 0644 -o root -g root \"$BUNDLE_DIR/ca.crt\" \"$INSTALL_DIR/ca.crt\"\n")
	b.WriteString("install -m 0644 -o root -g root \"$BUNDLE_DIR/agent-flags.txt\" \"$INSTALL_DIR/agent-flags.txt\"\n")
	b.WriteString("install -m 0600 -o \"$SERVICE_USER\" -g \"$SERVICE_USER\" \"$BUNDLE_DIR/client.key\" \"$INSTALL_DIR/client.key\"\n")
	b.WriteString("chown \"$SERVICE_USER:$SERVICE_USER\" \"$INSTALL_DIR\"\n")
	b.WriteString("chmod 0750 \"$INSTALL_DIR\"\n\n")
	b.WriteString("cat > \"/etc/systemd/system/$SERVICE_NAME.service\" <<'UNIT'\n")
	b.WriteString("[Unit]\n")
	fmt.Fprintf(&b, "Description=SQL Audit Agent (instance %s)\n", instanceID)
	b.WriteString("After=network-online.target\n")
	b.WriteString("Wants=network-online.target\n\n")
	b.WriteString("[Service]\n")
	b.WriteString("Type=simple\n")
	b.WriteString("User=sqlaudit\n")
	b.WriteString("Group=sqlaudit\n")
	b.WriteString("WorkingDirectory=" + installDir + "\n")
	fmt.Fprintf(&b, "ExecStart=%s/%s %s\n", installDir, binaryName, flagsLine)
	b.WriteString("Restart=always\n")
	b.WriteString("RestartSec=5\n")
	b.WriteString("NoNewPrivileges=true\n")
	b.WriteString("PrivateTmp=true\n")
	b.WriteString("ProtectSystem=strict\n")
	b.WriteString("ProtectHome=true\n")
	b.WriteString("ReadWritePaths=" + installDir + "\n\n")
	b.WriteString("[Install]\n")
	b.WriteString("WantedBy=multi-user.target\n")
	b.WriteString("UNIT\n\n")
	b.WriteString("systemctl daemon-reload\n")
	b.WriteString("systemctl enable \"$SERVICE_NAME.service\"\n")
	b.WriteString("systemctl restart \"$SERVICE_NAME.service\"\n")
	b.WriteString("echo \"SQL Audit agent installed and started as $SERVICE_NAME.service.\"\n")
	return b.String()
}

// exitCheck returns a PowerShell line failing the installer when the previous
// native command exited non-zero ($ErrorActionPreference does not cover them).
func exitCheck(what string) string {
	return "if ($LASTEXITCODE -ne 0) { throw \"" + what + " failed with exit code $LASTEXITCODE\" }\n"
}

func windowsInstallScript(cfg agentConfig, instanceID string) string {
	var b strings.Builder
	b.WriteString("# Installs the SQL Audit agent as a Windows service.\n")
	b.WriteString("# Run from an elevated PowerShell prompt in the extracted bundle directory.\n")
	b.WriteString("$ErrorActionPreference = 'Stop'\n")
	b.WriteString("$ServiceName = 'SqlAuditAgent'\n")
	fmt.Fprintf(&b, "$DisplayName = 'SQL Audit Agent (%s)'\n", instanceID)
	b.WriteString("$InstallDir = Join-Path $env:ProgramFiles 'SQLAuditAgent'\n")
	b.WriteString("$BundleDir = Split-Path -Parent $MyInvocation.MyCommand.Path\n")
	fmt.Fprintf(&b, "$BinaryName = '%s'\n", cfg.binaryName)
	b.WriteString("$InstallBinary = Join-Path $InstallDir $BinaryName\n\n")
	b.WriteString("# Stop and remove any previous service so the binary can be replaced.\n")
	b.WriteString("if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {\n")
	b.WriteString("    Stop-Service -Name $ServiceName -Force\n")
	b.WriteString("    sc.exe delete $ServiceName | Out-Null\n")
	b.WriteString("    " + exitCheck("sc.exe delete"))
	b.WriteString("    Start-Sleep -Seconds 2\n")
	b.WriteString("}\n\n")
	b.WriteString("# Restrict the install directory to SYSTEM and Administrators BEFORE any\n")
	b.WriteString("# secret is copied into it.\n")
	b.WriteString("New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null\n")
	b.WriteString("icacls $InstallDir /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null\n")
	b.WriteString(exitCheck("icacls on install directory") + "\n")
	b.WriteString("Copy-Item (Join-Path $BundleDir $BinaryName) $InstallBinary -Force\n")
	b.WriteString("Copy-Item (Join-Path $BundleDir 'client.crt') $InstallDir -Force\n")
	b.WriteString("Copy-Item (Join-Path $BundleDir 'client.key') $InstallDir -Force\n")
	b.WriteString("Copy-Item (Join-Path $BundleDir 'ca.crt') $InstallDir -Force\n")
	b.WriteString("Copy-Item (Join-Path $BundleDir 'agent-flags.txt') $InstallDir -Force\n\n")
	b.WriteString("# The client private key is only readable by SYSTEM and Administrators.\n")
	b.WriteString("icacls (Join-Path $InstallDir 'client.key') /inheritance:r /grant:r '*S-1-5-18:F' '*S-1-5-32-544:F' | Out-Null\n")
	b.WriteString(exitCheck("icacls on key file") + "\n")
	b.WriteString("$binPath = '\"' + $InstallBinary + '\"'")
	fmt.Fprintf(&b, " + ' --controld-addr %s --instance-id %s", cfg.advertiseAddr, instanceID)
	b.WriteString(" --tls-cert \"' + (Join-Path $InstallDir 'client.crt')")
	b.WriteString(" + '\" --tls-key \"' + (Join-Path $InstallDir 'client.key')")
	b.WriteString(" + '\" --tls-ca \"' + (Join-Path $InstallDir 'ca.crt')")
	fmt.Fprintf(&b, " + '\" --tls-domain %s --buffer-path \"' + (Join-Path $InstallDir '%s') + '\"'", cfg.tlsDomain, defaultBufferPath)
	b.WriteString("\n\n")
	b.WriteString("sc.exe create $ServiceName binPath= $binPath start= auto DisplayName= $DisplayName | Out-Null\n")
	b.WriteString(exitCheck("sc.exe create"))
	b.WriteString("sc.exe failure $ServiceName reset= 86400 actions= restart/5000/restart/5000/restart/5000 | Out-Null\n")
	b.WriteString(exitCheck("sc.exe failure"))
	b.WriteString("sc.exe start $ServiceName | Out-Null\n")
	b.WriteString(exitCheck("sc.exe start"))
	b.WriteString("Write-Host \"SQL Audit agent installed and started as service $ServiceName.\"\n")
	return b.String()
}
