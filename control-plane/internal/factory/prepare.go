package factory

import (
	"archive/zip"
	"bytes"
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
	confName               = "agent.conf"
	auditPathPlaceholder   = `D:\SqlAudit\*.sqlaudit`
)

// Options configures agent bundle generation. GRPCAdvertiseAddr must be an
// https://host:port endpoint; AgentBinary is the embedded agent executable
// and AgentBinaryName its file name inside the bundle (default "agent-bin").
// MasterKey decrypts the stored SQL password, in memory only, for agent.conf.
type Options struct {
	GRPCAdvertiseAddr string
	AgentBinary       []byte
	AgentBinaryName   string
	MasterKey         []byte
	// SetupStub is the prebuilt Windows setup executable PrepareInstaller
	// prepends to the payload (windows only).
	SetupStub []byte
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
	confName:              true,
	"install-systemd.sh":  true,
	"install-windows.ps1": true,
	"run-agent.cmd":       true,
	"run-agent.sh":        true,
	"setup-sql-audit.sql": true,
	"readme.txt":          true,
	defaultBufferPath:     true,
}

type agentConfig struct {
	advertiseAddr string
	tlsDomain     string
	binaryName    string
	binary        []byte
}

// material is everything minted for one instance that both the ZIP bundle and
// the installers embed. Call clear when done: it holds the private key and conf.
type material struct {
	cfg     agentConfig
	inst    store.InstanceRecord
	certPEM []byte
	keyPEM  []byte
	conf    []byte
	caPEM   []byte
}

func (m material) clear() {
	clear(m.keyPEM)
	clear(m.conf)
}

// prepareMaterial loads instanceID, mints its client certificate (identity =
// instance id) and renders agent.conf. It is shared by PrepareAgent and
// PrepareInstaller so both emit identical credentials and settings.
func prepareMaterial(ctx context.Context, st *store.Store, authority *ca.CA, opts Options, instanceID string, w io.Writer) (material, error) {
	if authority == nil {
		return material{}, errors.New("prepare agent: CA is required")
	}
	if w == nil {
		return material{}, errors.New("prepare agent: output writer is required")
	}
	cfg, err := validateOptions(opts)
	if err != nil {
		return material{}, err
	}
	inst, err := st.GetInstance(ctx, instanceID)
	if err != nil {
		return material{}, fmt.Errorf("prepare agent for instance %q: %w", instanceID, err)
	}
	// The CA validates the certificate identity (empty ids, control
	// characters and path separators are refused); surface its error.
	certPEM, keyPEM, err := authority.IssueClientCert(inst.ID)
	if err != nil {
		return material{}, fmt.Errorf("issue client certificate for instance %q: %w", inst.ID, err)
	}
	// Some identities the CA accepts are still unsafe inside installer
	// scripts or file names; refuse those too before emitting anything.
	if err := validateID(inst.ID); err != nil {
		clear(keyPEM)
		return material{}, fmt.Errorf("prepare agent for instance %q: %w", inst.ID, err)
	}
	conf, err := agentConf(cfg, inst, opts.MasterKey)
	if err != nil {
		clear(keyPEM)
		return material{}, fmt.Errorf("prepare agent for instance %q: %w", inst.ID, err)
	}
	return material{cfg: cfg, inst: inst, certPEM: certPEM, keyPEM: keyPEM, conf: conf, caPEM: authority.CertPEM()}, nil
}

// PrepareAgent loads instanceID, mints its client certificate with identity =
// instance id and writes a ready-to-install ZIP bundle to w.
func PrepareAgent(ctx context.Context, st *store.Store, authority *ca.CA, opts Options, instanceID string, w io.Writer) (BundleInfo, error) {
	m, err := prepareMaterial(ctx, st, authority, opts, instanceID, w)
	if err != nil {
		return BundleInfo{}, err
	}
	defer m.clear()
	cfg, inst := m.cfg, m.inst

	entries := []archiveEntry{
		{cfg.binaryName, cfg.binary, 0o755},
		{"client.crt", m.certPEM, 0o644},
		{"client.key", m.keyPEM, 0o600},
		{"ca.crt", m.caPEM, 0o644},
		{confName, m.conf, 0o600},
		{"install-systemd.sh", []byte(systemdInstallScript(cfg, inst.ID)), 0o755},
		{"install-windows.ps1", []byte(windowsInstallScript(cfg, inst.ID)), 0o644},
		{"run-agent.cmd", []byte(runAgentCmd(cfg)), 0o644},
		{"run-agent.sh", []byte(runAgentSh(cfg)), 0o755},
		{"setup-sql-audit.sql", []byte(setupSQLAuditScript(inst.Categories)), 0o644},
		{"README.txt", []byte(readmeText(cfg, inst.ID)), 0o644},
	}
	files, err := writeZip(w, entries)
	if err != nil {
		return BundleInfo{}, err
	}
	return BundleInfo{InstanceID: inst.ID, Files: files}, nil
}

type archiveEntry struct {
	name string
	data []byte
	mode int64
}

func writeZip(w io.Writer, entries []archiveEntry) ([]string, error) {
	zw := zip.NewWriter(w)
	files := make([]string, 0, len(entries))
	for _, e := range entries {
		fw, err := zw.CreateHeader(&zip.FileHeader{Name: e.name, Method: zip.Deflate})
		if err != nil {
			_ = zw.Close()
			return nil, fmt.Errorf("write bundle entry %s: %w", e.name, err)
		}
		if _, err := fw.Write(e.data); err != nil {
			_ = zw.Close()
			return nil, fmt.Errorf("write bundle entry %s: %w", e.name, err)
		}
		files = append(files, e.name)
	}
	if err := zw.Close(); err != nil {
		return nil, fmt.Errorf("finish agent bundle: %w", err)
	}
	return files, nil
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

const defaultSQLPort = 1433

// confVars lists every agent.conf key in contract order with its one-line
// explanation; agent.conf comments and the README table both derive from it.
var confVars = []struct{ key, desc string }{
	{"CONTROLD_ADDR", "https://host:port of the control plane gRPC endpoint (mTLS)"},
	{"INSTANCE_ID", "identity of this agent; must match the client certificate"},
	{"TLS_CERT", "mTLS client certificate file (relative to this file)"},
	{"TLS_KEY", "mTLS client private key file (keep secret)"},
	{"TLS_CA", "internal CA certificate the agent trusts"},
	{"TLS_DOMAIN", "server name expected in the control plane certificate"},
	{"BUFFER_PATH", "local on-disk buffer for events not yet delivered"},
	{"BUFFER_MAX_MB", "maximum size of the local buffer in MB"},
	{"SOURCE", "event source: sqlserver (real audit files) or mock (synthetic test data)"},
	{"SQL_HOST", "SQL Server host name or address"},
	{"SQL_PORT", "SQL Server TCP port"},
	{"SQL_AUTH", "SQL Server authentication: windows or sql"},
	{"SQL_USER", "SQL login name (only when SQL_AUTH=sql)"},
	{"SQL_PASSWORD", "SQL login password (only when SQL_AUTH=sql); this file is protected like the key"},
	{"SQL_TRUST_CERT", "true accepts the SQL Server TLS certificate without validation; false validates it"},
	{"AUDIT_PATH", `file pattern of the SQL Server audit files, e.g. <dir>\*.sqlaudit (not just the folder)`},
	{"POLL_SECONDS", "seconds between reads of new audit records"},
	{"START_FROM", "now = only new events; beginning = read existing audit files from the start"},
	{"CATEGORIES", "comma list of event categories to collect (login,permission,ddl,dml,admin); empty = all"},
}

// confLine rejects values that could break the one-line KEY=VALUE format.
func confLine(key, value string) (string, error) {
	if strings.ContainsAny(value, "\r\n\x00") {
		return "", fmt.Errorf("%s contains a line break or control character", key)
	}
	return key + "=" + quoteConfValue(value) + "\n", nil
}

// quoteConfValue wraps in double quotes the values the agent would otherwise
// alter when parsing: a trailing " #" comment, surrounding spaces, or a
// leading double quote. The agent strips the outer quotes.
func quoteConfValue(v string) string {
	if v != strings.TrimSpace(v) || strings.Contains(v, " #") || strings.Contains(v, "\t#") ||
		strings.HasPrefix(v, `"`) {
		return `"` + v + `"`
	}
	return v
}

// agentConf renders the fully commented agent.conf prefilled from inst. The
// SQL password is decrypted in memory only for this file.
func agentConf(cfg agentConfig, inst store.InstanceRecord, masterKey []byte) ([]byte, error) {
	var password []byte
	if len(inst.SQLPasswordEnc) > 0 {
		pt, err := openSecret(masterKey, inst.SQLPasswordEnc)
		if err != nil {
			return nil, fmt.Errorf("decrypt sql password: %w", err)
		}
		password = pt
		defer clear(pt)
	}
	auth := inst.SQLAuth
	if auth == "" {
		auth = "sql"
	}
	auditPath := inst.AuditPath
	port := inst.Port
	if port == 0 {
		port = defaultSQLPort
	}
	values := map[string]string{
		"CONTROLD_ADDR": cfg.advertiseAddr, "INSTANCE_ID": inst.ID,
		"TLS_CERT": "client.crt", "TLS_KEY": "client.key", "TLS_CA": "ca.crt",
		"TLS_DOMAIN": cfg.tlsDomain, "BUFFER_PATH": defaultBufferPath, "BUFFER_MAX_MB": "64",
		"SOURCE": "sqlserver", "SQL_HOST": inst.Host, "SQL_PORT": strconv.Itoa(port),
		"SQL_AUTH": auth, "SQL_USER": inst.SQLUsername, "SQL_PASSWORD": string(password),
		"SQL_TRUST_CERT": "true", "AUDIT_PATH": auditPath, "POLL_SECONDS": "5",
		"START_FROM": "now", "CATEGORIES": inst.Categories,
	}
	if auditPath == "" {
		values["AUDIT_PATH"] = auditPathPlaceholder
	}
	var b bytes.Buffer
	fmt.Fprintf(&b, "# SQL Audit agent configuration - instance %s\n", inst.ID)
	b.WriteString("# KEY=VALUE, one per line; lines starting with # are comments.\n")
	b.WriteString("# Relative paths resolve against this file's directory.\n")
	b.WriteString("# This file may hold the SQL password: keep it private (installers set 0600 / SYSTEM+Administrators).\n")
	for _, v := range confVars {
		line, err := confLine(v.key, values[v.key])
		if err != nil {
			return nil, err
		}
		b.WriteString("\n# " + v.key + ": " + v.desc + "\n")
		switch {
		case v.key == "SQL_PASSWORD" && len(password) == 0:
			b.WriteString("# NOTE: SQL_PASSWORD is empty - set this when SQL_AUTH=sql.\n")
		case v.key == "AUDIT_PATH" && auditPath == "":
			b.WriteString(`# NOTE: placeholder - set AUDIT_PATH to the file pattern <dir>\*.sqlaudit for the folder used in setup-sql-audit.sql (AUDIT_DIR), e.g. D:\SqlAudit\*.sqlaudit.` + "\n")
		}
		b.WriteString(line)
	}
	return b.Bytes(), nil
}

func runAgentCmd(cfg agentConfig) string {
	return "@echo off\r\n" +
		"rem Runs the agent in the foreground from this folder (no install). Ctrl+C stops it.\r\n" +
		"cd /d \"%~dp0\"\r\n" +
		"\"%~dp0" + cfg.binaryName + "\" --config agent.conf\r\n"
}

func runAgentSh(cfg agentConfig) string {
	return "#!/bin/sh\n" +
		"# Runs the agent in the foreground from this folder (no install). Ctrl+C stops it.\n" +
		"set -eu\n" +
		"cd \"$(dirname -- \"$0\")\"\n" +
		"chmod 0600 client.key agent.conf\n" +
		"chmod +x ./" + posixQuote(cfg.binaryName) + "\n" +
		"exec ./" + posixQuote(cfg.binaryName) + " --config agent.conf\n"
}

// categoryGroups maps each audit category to its SQL Server audit action groups.
var categoryGroups = []struct {
	category string
	groups   []string
}{
	{"login", []string{"SUCCESSFUL_LOGIN_GROUP", "FAILED_LOGIN_GROUP"}},
	{"permission", []string{"SERVER_PERMISSION_CHANGE_GROUP", "DATABASE_PERMISSION_CHANGE_GROUP", "SERVER_ROLE_MEMBER_CHANGE_GROUP", "DATABASE_ROLE_MEMBER_CHANGE_GROUP"}},
	{"ddl", []string{"DATABASE_OBJECT_CHANGE_GROUP", "SCHEMA_OBJECT_CHANGE_GROUP", "DATABASE_CHANGE_GROUP"}},
	{"dml", []string{"SCHEMA_OBJECT_ACCESS_GROUP"}},
	{"admin", []string{"BACKUP_RESTORE_GROUP", "SERVER_STATE_CHANGE_GROUP"}},
}

// setupSQLAuditScript returns an idempotent T-SQL script creating the server
// audit and specification for categories (CSV; empty selects all). It skips
// everything when the audit already exists and never drops anything.
func setupSQLAuditScript(categories string) string {
	selected := map[string]bool{}
	for _, c := range strings.Split(categories, ",") {
		selected[strings.ToLower(strings.TrimSpace(c))] = true
	}
	all := len(selected) == 1 && selected[""]
	var groups []string
	for _, cg := range categoryGroups {
		if all || selected[cg.category] {
			groups = append(groups, cg.groups...)
		}
	}
	var b strings.Builder
	b.WriteString("-- SQL Audit: creates the SQL Server audit the agent reads. Safe to re-run:\n")
	b.WriteString("-- nothing is changed when the audit already exists, and nothing is removed.\n")
	b.WriteString("-- Run with sqlcmd, passing the audit folder (must exist and be writable by the\n")
	b.WriteString("-- SQL Server service account). AUDIT_PATH in agent.conf is the file pattern\n")
	b.WriteString("-- <dir>\\*.sqlaudit, e.g. D:\\SqlAudit\\*.sqlaudit, not just the folder:\n")
	b.WriteString("--   sqlcmd -S <host> -E -i setup-sql-audit.sql -v AUDIT_DIR=\"D:\\SqlAudit\"\n")
	b.WriteString("USE [master];\nGO\n\n")
	b.WriteString("IF NOT EXISTS (SELECT 1 FROM sys.server_audits WHERE name = N'SqlAuditPlatform')\nBEGIN\n")
	b.WriteString("    CREATE SERVER AUDIT [SqlAuditPlatform]\n")
	b.WriteString("    TO FILE (FILEPATH = N'$(AUDIT_DIR)', MAXSIZE = 100 MB, MAX_ROLLOVER_FILES = 20, RESERVE_DISK_SPACE = OFF)\n")
	b.WriteString("    WITH (QUEUE_DELAY = 1000, ON_FAILURE = CONTINUE);\n\n")
	b.WriteString("    CREATE SERVER AUDIT SPECIFICATION [SqlAuditPlatform_Spec]\n")
	b.WriteString("    FOR SERVER AUDIT [SqlAuditPlatform]\n")
	for i, g := range groups {
		sep := ","
		if i == len(groups)-1 {
			sep = ""
		}
		b.WriteString("        ADD (" + g + ")" + sep + "\n")
	}
	b.WriteString("    WITH (STATE = ON);\n\n")
	b.WriteString("    ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = ON);\n")
	b.WriteString("END\nGO\n")
	return b.String()
}

func readmeText(cfg agentConfig, instanceID string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "SQL Audit Agent - instance %s\n", instanceID)
	b.WriteString("========================================\n\n")
	b.WriteString("Everything is in this folder. The only file you edit is agent.conf.\n")
	fmt.Fprintf(&b, "Endpoint: %s\n\n", cfg.advertiseAddr)
	b.WriteString("Steps\n")
	b.WriteString("  1. Edit agent.conf: set SQL_PASSWORD if empty (SQL_AUTH=sql) and AUDIT_PATH.\n")
	b.WriteString("  2. Optional: create the SQL Server audit (skip if you already have one):\n")
	b.WriteString("       sqlcmd -S <host> -E -i setup-sql-audit.sql -v AUDIT_DIR=\"<audit folder>\"\n")
	b.WriteString("     AUDIT_PATH in agent.conf must be the matching file pattern <dir>\\*.sqlaudit\n")
	b.WriteString("     (e.g. D:\\SqlAudit\\*.sqlaudit), not just the folder.\n")
	b.WriteString("     It is idempotent and never drops anything.\n")
	b.WriteString("  3. Run it:\n")
	b.WriteString("       Test, foreground:  run-agent.cmd (Windows)  /  sh run-agent.sh (Linux)\n")
	b.WriteString("       Install service:   powershell -ExecutionPolicy Bypass -File install-windows.ps1 [-Check]\n")
	b.WriteString("                          sh install-systemd.sh [--check]   (as root)\n")
	b.WriteString("     -Check / --check runs the agent with --check first and aborts on failure.\n\n")
	b.WriteString("Bundle contents\n")
	fmt.Fprintf(&b, "  %-20s agent executable\n", cfg.binaryName)
	fmt.Fprintf(&b, "  %-20s mTLS client certificate (agent identity: %s)\n", "client.crt", instanceID)
	fmt.Fprintf(&b, "  %-20s mTLS client private key (keep secret)\n", "client.key")
	fmt.Fprintf(&b, "  %-20s internal CA certificate the agent trusts\n", "ca.crt")
	fmt.Fprintf(&b, "  %-20s all agent settings (may hold the SQL password; keep secret)\n", confName)
	fmt.Fprintf(&b, "  %-20s foreground runners for local testing\n", "run-agent.cmd/.sh")
	fmt.Fprintf(&b, "  %-20s Linux systemd service installer (run as root)\n", "install-systemd.sh")
	fmt.Fprintf(&b, "  %-20s Windows service installer (run elevated)\n", "install-windows.ps1")
	fmt.Fprintf(&b, "  %-20s idempotent SQL Server audit setup (T-SQL)\n", "setup-sql-audit.sql")
	b.WriteString("\nagent.conf variables\n")
	for _, v := range confVars {
		fmt.Fprintf(&b, "  %-15s %s\n", v.key, v.desc)
	}
	b.WriteString("\nThe ZIP format does not preserve POSIX file modes. The installers copy\n")
	b.WriteString("client.key and agent.conf with mode 0600 on Linux and restrict them to SYSTEM\n")
	b.WriteString("and Administrators on Windows; do not loosen those permissions.\n")
	return b.String()
}

func systemdInstallScript(cfg agentConfig, instanceID string) string {
	binaryName := cfg.binaryName
	installDir := "/opt/sqlaudit-agent"
	serviceName := "sqlaudit-agent"
	var b strings.Builder
	b.WriteString("#!/bin/sh\n")
	b.WriteString("# Installs the SQL Audit agent as a systemd service.\n")
	b.WriteString("# Run as root from the extracted bundle directory.\n")
	b.WriteString("# Usage: sh install-systemd.sh [--check]\n")
	b.WriteString("#   --check  run the agent with --check first and abort on failure.\n")
	b.WriteString("set -eu\n\n")
	b.WriteString("CHECK=0\n")
	b.WriteString("for arg in \"$@\"; do\n")
	b.WriteString("    case \"$arg\" in\n")
	b.WriteString("        --check) CHECK=1 ;;\n")
	b.WriteString("        *) echo \"unknown option: $arg\" >&2; exit 2 ;;\n")
	b.WriteString("    esac\n")
	b.WriteString("done\n\n")
	b.WriteString("BUNDLE_DIR=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\n")
	b.WriteString("SERVICE_USER=sqlaudit\n")
	b.WriteString("SERVICE_NAME=" + serviceName + "\n")
	b.WriteString("INSTALL_DIR=" + installDir + "\n")
	b.WriteString("BINARY_NAME=" + posixQuote(binaryName) + "\n\n")
	b.WriteString("if [ \"$(id -u)\" -ne 0 ]; then\n")
	b.WriteString("    echo \"install-systemd.sh must run as root\" >&2\n")
	b.WriteString("    exit 1\n")
	b.WriteString("fi\n\n")
	b.WriteString("# Validate the configuration before changing anything on this host.\n")
	b.WriteString("if [ \"$CHECK\" -eq 1 ]; then\n")
	b.WriteString("    chmod +x \"$BUNDLE_DIR/$BINARY_NAME\"\n")
	b.WriteString("    if ! \"$BUNDLE_DIR/$BINARY_NAME\" --config \"$BUNDLE_DIR/agent.conf\" --check; then\n")
	b.WriteString("        echo \"agent --check failed; nothing was installed\" >&2\n")
	b.WriteString("        exit 1\n")
	b.WriteString("    fi\n")
	b.WriteString("fi\n\n")
	b.WriteString("if ! id -u \"$SERVICE_USER\" >/dev/null 2>&1; then\n")
	b.WriteString("    useradd --system --home-dir \"$INSTALL_DIR\" --shell /usr/sbin/nologin \"$SERVICE_USER\"\n")
	b.WriteString("fi\n\n")
	b.WriteString("mkdir -p \"$INSTALL_DIR\"\n")
	b.WriteString("install -m 0755 -o root -g root \"$BUNDLE_DIR/$BINARY_NAME\" \"$INSTALL_DIR/$BINARY_NAME\"\n")
	b.WriteString("install -m 0644 -o root -g root \"$BUNDLE_DIR/client.crt\" \"$INSTALL_DIR/client.crt\"\n")
	b.WriteString("install -m 0644 -o root -g root \"$BUNDLE_DIR/ca.crt\" \"$INSTALL_DIR/ca.crt\"\n")
	b.WriteString("install -m 0600 -o \"$SERVICE_USER\" -g \"$SERVICE_USER\" \"$BUNDLE_DIR/client.key\" \"$INSTALL_DIR/client.key\"\n")
	b.WriteString("install -m 0600 -o \"$SERVICE_USER\" -g \"$SERVICE_USER\" \"$BUNDLE_DIR/agent.conf\" \"$INSTALL_DIR/agent.conf\"\n")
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
	fmt.Fprintf(&b, "ExecStart=%s/%s --config %s/%s\n", installDir, binaryName, installDir, confName)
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
	b.WriteString("# -Check runs the agent with --check first and aborts on failure.\n")
	b.WriteString("param([switch]$Check)\n")
	b.WriteString("$ErrorActionPreference = 'Stop'\n")
	b.WriteString("$ServiceName = 'SqlAuditAgent'\n")
	fmt.Fprintf(&b, "$DisplayName = 'SQL Audit Agent (%s)'\n", instanceID)
	b.WriteString("$InstallDir = Join-Path $env:ProgramFiles 'SQLAuditAgent'\n")
	b.WriteString("$BundleDir = Split-Path -Parent $MyInvocation.MyCommand.Path\n")
	fmt.Fprintf(&b, "$BinaryName = '%s'\n", cfg.binaryName)
	b.WriteString("$InstallBinary = Join-Path $InstallDir $BinaryName\n")
	b.WriteString("$InstallConf = Join-Path $InstallDir 'agent.conf'\n\n")
	b.WriteString("# Validate the configuration before changing anything on this host.\n")
	b.WriteString("if ($Check) {\n")
	b.WriteString("    & (Join-Path $BundleDir $BinaryName) --config (Join-Path $BundleDir 'agent.conf') --check\n")
	b.WriteString("    " + exitCheck("agent --check"))
	b.WriteString("}\n\n")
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
	b.WriteString("Copy-Item (Join-Path $BundleDir 'agent.conf') $InstallDir -Force\n\n")
	b.WriteString("# The private key and agent.conf (may hold the SQL password) are only readable\n")
	b.WriteString("# by SYSTEM and Administrators.\n")
	b.WriteString("icacls (Join-Path $InstallDir 'client.key') /inheritance:r /grant:r '*S-1-5-18:F' '*S-1-5-32-544:F' | Out-Null\n")
	b.WriteString(exitCheck("icacls on key file"))
	b.WriteString("icacls (Join-Path $InstallDir 'agent.conf') /inheritance:r /grant:r '*S-1-5-18:F' '*S-1-5-32-544:F' | Out-Null\n")
	b.WriteString(exitCheck("icacls on agent.conf") + "\n")
	b.WriteString("$binPath = '\"' + $InstallBinary + '\" --config \"' + $InstallConf + '\"'\n\n")
	b.WriteString("sc.exe create $ServiceName binPath= $binPath start= auto DisplayName= $DisplayName | Out-Null\n")
	b.WriteString(exitCheck("sc.exe create"))
	b.WriteString("sc.exe failure $ServiceName reset= 86400 actions= restart/5000/restart/5000/restart/5000 | Out-Null\n")
	b.WriteString(exitCheck("sc.exe failure"))
	b.WriteString("sc.exe start $ServiceName | Out-Null\n")
	b.WriteString(exitCheck("sc.exe start"))
	b.WriteString("Write-Host \"SQL Audit agent installed and started as service $ServiceName.\"\n")
	return b.String()
}
