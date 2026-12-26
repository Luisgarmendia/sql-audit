package factory

import (
	"archive/zip"
	"bytes"
	"context"
	"crypto/ecdsa"
	"crypto/x509"
	"encoding/pem"
	"io"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/store"
)

var fakeAgentBinary = []byte("fake-agent-binary-contents")

func newTestCA(t *testing.T) *ca.CA {
	t.Helper()
	authority, err := ca.LoadOrCreate(t.TempDir(), testKey(t))
	if err != nil {
		t.Fatalf("load or create CA: %v", err)
	}
	return authority
}

func registerTestInstance(t *testing.T, st *store.Store, id string) {
	t.Helper()
	in := validInput()
	in.ID = id
	if _, err := Register(context.Background(), st, prepKey, in); err != nil {
		t.Fatalf("register %s: %v", id, err)
	}
}

func readZip(t *testing.T, data []byte) map[string][]byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		t.Fatalf("open zip: %v", err)
	}
	entries := map[string][]byte{}
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open zip entry %s: %v", f.Name, err)
		}
		b, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatalf("read zip entry %s: %v", f.Name, err)
		}
		if _, dup := entries[f.Name]; dup {
			t.Fatalf("duplicate zip entry %s", f.Name)
		}
		entries[f.Name] = b
	}
	return entries
}

// prepKey is the fixed master key the prepare tests register with, so
// PrepareAgent can decrypt the stored password.
var prepKey = bytes.Repeat([]byte{5}, 32)

func prepOpts(addr string) Options {
	return Options{GRPCAdvertiseAddr: addr, AgentBinary: fakeAgentBinary, MasterKey: prepKey}
}

// parseConf parses the KEY=VALUE lines of agent.conf (comments ignored) and
// fails on a duplicate key.
func parseConf(t *testing.T, data []byte) map[string]string {
	t.Helper()
	m := map[string]string{}
	for _, l := range strings.Split(string(data), "\n") {
		l = strings.TrimSpace(l)
		if l == "" || strings.HasPrefix(l, "#") {
			continue
		}
		k, v, ok := strings.Cut(l, "=")
		if !ok {
			t.Fatalf("agent.conf line without '=': %q", l)
		}
		if _, dup := m[k]; dup {
			t.Fatalf("duplicate key %s", k)
		}
		m[k] = v
	}
	return m
}

var confKeys = []string{
	"CONTROLD_ADDR", "INSTANCE_ID", "TLS_CERT", "TLS_KEY", "TLS_CA", "TLS_DOMAIN",
	"BUFFER_PATH", "BUFFER_MAX_MB", "SOURCE", "SQL_HOST", "SQL_PORT", "SQL_AUTH",
	"SQL_USER", "SQL_PASSWORD", "SQL_TRUST_CERT", "AUDIT_PATH", "POLL_SECONDS",
	"START_FROM", "CATEGORIES",
}

func TestPrepareAgentBundle(t *testing.T) {
	st := newFactoryStore(t)
	authority := newTestCA(t)
	registerTestInstance(t, st, "inst-01")
	ctx := context.Background()

	const addr = "https://controld.example:9443"
	var buf bytes.Buffer
	info, err := PrepareAgent(ctx, st, authority, prepOpts(addr), "inst-01", &buf)
	if err != nil {
		t.Fatalf("prepare agent: %v", err)
	}
	if info.InstanceID != "inst-01" {
		t.Fatalf("bundle instance id = %q", info.InstanceID)
	}
	wantNames := []string{
		"agent-bin", "client.crt", "client.key", "ca.crt", "agent.conf",
		"install-systemd.sh", "install-windows.ps1", "uninstall-systemd.sh", "uninstall-windows.ps1", "run-agent.cmd", "run-agent.sh",
		"setup-sql-audit.sql", "README.txt",
	}
	if !slices.Equal(info.Files, wantNames) {
		t.Fatalf("bundle files = %v, want %v", info.Files, wantNames)
	}
	entries := readZip(t, buf.Bytes())
	if len(entries) != len(wantNames) {
		t.Fatalf("zip has %d entries, want %d: %v", len(entries), len(wantNames), info.Files)
	}
	for _, name := range wantNames {
		if _, ok := entries[name]; !ok {
			t.Errorf("zip entry %q missing", name)
		}
	}
	if !bytes.Equal(entries["agent-bin"], fakeAgentBinary) {
		t.Fatal("embedded agent binary mismatch")
	}
	if !bytes.Equal(entries["ca.crt"], authority.CertPEM()) {
		t.Fatal("ca.crt does not match the CA certificate")
	}

	cert := parseClientCert(t, entries["client.crt"])
	roots := x509.NewCertPool()
	if !roots.AppendCertsFromPEM(authority.CertPEM()) {
		t.Fatal("bad CA PEM")
	}
	if _, err := cert.Verify(x509.VerifyOptions{
		Roots: roots, KeyUsages: []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth},
	}); err != nil {
		t.Fatalf("client cert does not verify against CA: %v", err)
	}
	identity, err := ca.ClientIdentity(cert)
	if err != nil || identity != "inst-01" {
		t.Fatalf("client cert identity = %q, err %v", identity, err)
	}
	keyBlock, _ := pem.Decode(entries["client.key"])
	if keyBlock == nil || keyBlock.Type != "PRIVATE KEY" {
		t.Fatal("client.key is not a PKCS#8 private key PEM")
	}
	keyAny, err := x509.ParsePKCS8PrivateKey(keyBlock.Bytes)
	if err != nil {
		t.Fatalf("parse client key: %v", err)
	}
	priv, ok := keyAny.(*ecdsa.PrivateKey)
	if !ok {
		t.Fatal("client key is not ECDSA")
	}
	pub, ok := cert.PublicKey.(*ecdsa.PublicKey)
	if !ok || !priv.PublicKey.Equal(pub) {
		t.Fatal("client.key does not match client.crt")
	}

	rawConf := string(entries["agent.conf"])
	conf := parseConf(t, entries["agent.conf"])
	for _, k := range confKeys {
		if _, ok := conf[k]; !ok {
			t.Errorf("agent.conf missing key %s", k)
		}
		if !strings.Contains(rawConf, "# "+k+":") {
			t.Errorf("agent.conf has no explanation comment for %s", k)
		}
	}
	if len(conf) != len(confKeys) {
		t.Errorf("agent.conf has %d keys, want %d", len(conf), len(confKeys))
	}
	wantConf := map[string]string{
		"CONTROLD_ADDR": addr, "INSTANCE_ID": "inst-01", "TLS_CERT": "client.crt",
		"TLS_KEY": "client.key", "TLS_CA": "ca.crt", "TLS_DOMAIN": "controld.example",
		"BUFFER_PATH": "audit-buffer.dat", "SOURCE": "sqlserver", "SQL_HOST": "db01.example",
		"SQL_PORT": "1433", "SQL_AUTH": "sql", "SQL_USER": "sa", "SQL_PASSWORD": testPassword,
		"SQL_TRUST_CERT": "true", "POLL_SECONDS": "5", "START_FROM": "now",
		"CATEGORIES": "login,permission,ddl",
	}
	for k, want := range wantConf {
		if conf[k] != want {
			t.Errorf("agent.conf %s = %q, want %q", k, conf[k], want)
		}
	}
	if conf["AUDIT_PATH"] != `D:\SqlAudit\*.sqlaudit` || !strings.Contains(rawConf, "set AUDIT_PATH") {
		t.Errorf("AUDIT_PATH should carry the file pattern placeholder with a comment, got %q", conf["AUDIT_PATH"])
	}

	systemd := string(entries["install-systemd.sh"])
	for _, want := range []string{
		"ExecStart=/opt/sql-audit-platform/agent/inst-01/agent-bin --config /opt/sql-audit-platform/agent/inst-01/agent.conf",
		"systemctl enable", "client.key", "agent.conf", "0600", "User=sqlaudit", "--check",
	} {
		if !strings.Contains(systemd, want) {
			t.Errorf("install-systemd.sh missing %q:\n%s", want, systemd)
		}
	}
	windows := string(entries["install-windows.ps1"])
	for _, want := range []string{
		"sc.exe create", "binPath=", "agent-bin", "--config", "agent.conf", "client.key", "-Check", "--check",
	} {
		if !strings.Contains(windows, want) {
			t.Errorf("install-windows.ps1 missing %q:\n%s", want, windows)
		}
	}
	for _, name := range []string{"run-agent.cmd", "run-agent.sh"} {
		s := string(entries[name])
		if !strings.Contains(s, "--config agent.conf") || !strings.Contains(s, "agent-bin") {
			t.Errorf("%s:\n%s", name, s)
		}
	}
	readme := string(entries["README.txt"])
	for _, want := range []string{"inst-01", "agent.conf", "setup-sql-audit.sql", "run-agent", addr, "SQL_TRUST_CERT", `*.sqlaudit`} {
		if !strings.Contains(readme, want) {
			t.Errorf("README.txt missing %q:\n%s", want, readme)
		}
	}
	for _, k := range confKeys {
		if !strings.Contains(readme, k) {
			t.Errorf("README.txt variables table missing %s", k)
		}
	}

	// S13: the SQL password lives only in the protected agent.conf.
	for name, data := range entries {
		if name != "agent.conf" && bytes.Contains(data, []byte(testPassword)) {
			t.Errorf("bundle entry %s leaks the SQL password", name)
		}
	}
}

func TestPrepareAgentConfWithoutPasswordAndAuditPath(t *testing.T) {
	st := newFactoryStore(t)
	in := validInput()
	in.ID = "w1"
	in.SQLUsername, in.SQLPassword = "", ""
	in.AuditPath = `D:\SqlAudit\*.sqlaudit`
	in.Port = 14330
	in.Categories = "dml"
	if _, err := Register(context.Background(), st, prepKey, in); err != nil {
		t.Fatal(err)
	}
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), prepOpts("https://controld.example:9443"), "w1", &buf); err != nil {
		t.Fatal(err)
	}
	raw := readZip(t, buf.Bytes())["agent.conf"]
	conf := parseConf(t, raw)
	if conf["SQL_AUTH"] != "windows" || conf["SQL_USER"] != "" || conf["SQL_PASSWORD"] != "" ||
		conf["AUDIT_PATH"] != `D:\SqlAudit\*.sqlaudit` || conf["SQL_PORT"] != "14330" || conf["CATEGORIES"] != "dml" {
		t.Fatalf("conf: %v", conf)
	}
	if !strings.Contains(string(raw), "set this") {
		t.Error("empty SQL_PASSWORD should carry a 'set this' comment")
	}
}

func TestPrepareAgentWrongMasterKeyFailsWithoutOutput(t *testing.T) {
	st := newFactoryStore(t)
	registerTestInstance(t, st, "inst-01")
	var buf bytes.Buffer
	opts := prepOpts("https://controld.example:9443")
	opts.MasterKey = bytes.Repeat([]byte{9}, 32)
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), opts, "inst-01", &buf); err == nil {
		t.Fatal("wrong master key accepted")
	}
	if buf.Len() != 0 {
		t.Fatal("failed decrypt wrote output")
	}
}

func TestSetupSQLAuditScript(t *testing.T) {
	st := newFactoryStore(t)
	in := validInput()
	in.ID = "s1"
	in.Categories = "login,admin"
	if _, err := Register(context.Background(), st, prepKey, in); err != nil {
		t.Fatal(err)
	}
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), prepOpts("https://controld.example:9443"), "s1", &buf); err != nil {
		t.Fatal(err)
	}
	sqlText := string(readZip(t, buf.Bytes())["setup-sql-audit.sql"])
	for _, want := range []string{
		"$(AUDIT_DIR)", "CREATE SERVER AUDIT", "CREATE SERVER AUDIT SPECIFICATION", "TO FILE",
		"IF NOT EXISTS", "SUCCESSFUL_LOGIN_GROUP", "FAILED_LOGIN_GROUP",
		"BACKUP_RESTORE_GROUP", "SERVER_STATE_CHANGE_GROUP", "STATE = ON", `*.sqlaudit`,
	} {
		if !strings.Contains(sqlText, want) {
			t.Errorf("setup-sql-audit.sql missing %q:\n%s", want, sqlText)
		}
	}
	for _, not := range []string{
		"DATABASE_OBJECT_CHANGE_GROUP", "SCHEMA_OBJECT_ACCESS_GROUP", "SERVER_PERMISSION_CHANGE_GROUP",
	} {
		if strings.Contains(sqlText, not) {
			t.Errorf("setup-sql-audit.sql has group %q of an unselected category", not)
		}
	}
	code := strings.ToUpper(stripComments(sqlText))
	const allowedDrop = "DROP DATABASE AUDIT SPECIFICATION [SQLAUDITPLATFORM_DB];"
	if n := strings.Count(code, allowedDrop); n != 1 {
		t.Errorf("setup-sql-audit.sql stale-spec cleanup DROP appears %d times, want 1:\n%s", n, sqlText)
	}
	if rest := strings.ReplaceAll(code, allowedDrop, ""); strings.Contains(rest, "DROP ") {
		t.Errorf("setup-sql-audit.sql has a DROP other than the guarded stale-spec cleanup:\n%s", sqlText)
	}
	for _, never := range []string{"DROP SERVER AUDIT", "DROP SERVER AUDIT SPECIFICATION"} {
		if strings.Contains(code, never) {
			t.Errorf("setup-sql-audit.sql must keep the server audit and specification create-only: %q", never)
		}
	}
}

func TestSetupSQLAuditAllGroups(t *testing.T) {
	got := setupSQLAuditScript(store.InstanceRecord{Categories: "permission,ddl,dml"}, time.Now())
	for _, g := range []string{
		"SERVER_PERMISSION_CHANGE_GROUP", "DATABASE_PERMISSION_CHANGE_GROUP",
		"SERVER_ROLE_MEMBER_CHANGE_GROUP", "DATABASE_ROLE_MEMBER_CHANGE_GROUP",
		"DATABASE_OBJECT_CHANGE_GROUP", "SCHEMA_OBJECT_CHANGE_GROUP", "DATABASE_CHANGE_GROUP",
		"SCHEMA_OBJECT_ACCESS_GROUP",
	} {
		if !strings.Contains(got, g) {
			t.Errorf("missing group %s", g)
		}
	}
}

func parseClientCert(t *testing.T, certPEM []byte) *x509.Certificate {
	t.Helper()
	block, _ := pem.Decode(certPEM)
	if block == nil || block.Type != "CERTIFICATE" {
		t.Fatal("no certificate PEM block")
	}
	cert, err := x509.ParseCertificate(block.Bytes)
	if err != nil {
		t.Fatalf("parse certificate: %v", err)
	}
	return cert
}

func TestPrepareAgentCustomBinaryName(t *testing.T) {
	st := newFactoryStore(t)
	authority := newTestCA(t)
	registerTestInstance(t, st, "inst-01")
	var buf bytes.Buffer
	info, err := PrepareAgent(context.Background(), st, authority, Options{
		GRPCAdvertiseAddr: "https://controld.example:9443",
		AgentBinary:       fakeAgentBinary,
		MasterKey:         prepKey,
		AgentBinaryName:   "agent-bin.exe",
	}, "inst-01", &buf)
	if err != nil {
		t.Fatalf("prepare agent: %v", err)
	}
	if !slices.Contains(info.Files, "agent-bin.exe") || slices.Contains(info.Files, "agent-bin") {
		t.Fatalf("files = %v", info.Files)
	}
	entries := readZip(t, buf.Bytes())
	if !bytes.Equal(entries["agent-bin.exe"], fakeAgentBinary) {
		t.Fatal("custom-named binary missing or wrong")
	}
	if !strings.Contains(string(entries["install-windows.ps1"]), "agent-bin.exe") {
		t.Fatal("install-windows.ps1 does not use the custom binary name")
	}
	for _, name := range info.Files {
		if strings.Contains(name, "/") || strings.Contains(name, `\`) {
			t.Fatalf("zip entry %q is not a plain file name", name)
		}
	}
	for _, bad := range []string{"../evil", "sub/agent", `sub\agent`, "."} {
		var b bytes.Buffer
		if _, err := PrepareAgent(context.Background(), st, authority, Options{
			GRPCAdvertiseAddr: "https://controld.example:9443",
			AgentBinary:       fakeAgentBinary,
			MasterKey:         prepKey,
			AgentBinaryName:   bad,
		}, "inst-01", &b); err == nil {
			t.Errorf("binary name %q accepted", bad)
		}
		if b.Len() != 0 {
			t.Errorf("rejected binary name %q wrote output", bad)
		}
	}
}

func TestPrepareAgentRejectsNonHTTPSOrInvalidEndpoint(t *testing.T) {
	st := newFactoryStore(t)
	authority := newTestCA(t)
	registerTestInstance(t, st, "inst-01")
	for _, addr := range []string{
		"", "http://controld.example:9443", "controld.example:9443",
		"https://", "https:///path", "https://user@controld.example:9443",
		"https://controld.example:9443/extra",
	} {
		t.Run(addr, func(t *testing.T) {
			var buf bytes.Buffer
			_, err := PrepareAgent(context.Background(), st, authority, Options{
				GRPCAdvertiseAddr: addr,
				AgentBinary:       fakeAgentBinary,
				MasterKey:         prepKey,
			}, "inst-01", &buf)
			if err == nil {
				t.Fatal("endpoint accepted, want rejection")
			}
			if buf.Len() != 0 {
				t.Fatalf("rejected endpoint wrote %d bytes", buf.Len())
			}
		})
	}
	// An empty agent binary is not a valid bundle either.
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, authority, Options{
		GRPCAdvertiseAddr: "https://controld.example:9443",
	}, "inst-01", &buf); err == nil {
		t.Fatal("empty agent binary accepted")
	}
	if buf.Len() != 0 {
		t.Fatal("empty binary wrote output")
	}
}

func TestPrepareAgentRejectsUnsafeInstanceIDs(t *testing.T) {
	st := newFactoryStore(t)
	authority := newTestCA(t)
	ctx := context.Background()
	opts := Options{
		GRPCAdvertiseAddr: "https://controld.example:9443",
		AgentBinary:       fakeAgentBinary,
		MasterKey:         prepKey,
	}

	// The CA validates the certificate identity and its error must surface.
	if err := st.SaveInstance(ctx, store.InstanceRecord{
		ID: "bad/id", Name: "bad", Engine: "sqlserver", Host: "h", Port: 1433,
	}); err != nil {
		t.Fatalf("seed unsafe instance: %v", err)
	}
	var buf bytes.Buffer
	_, err := PrepareAgent(ctx, st, authority, opts, "bad/id", &buf)
	if err == nil {
		t.Fatal("unsafe id accepted")
	}
	if got, lerr := st.ListCertificates(ctx, "bad/id"); lerr != nil || len(got) != 0 {
		t.Fatalf("unsafe id left registry entries %+v (err %v)", got, lerr)
	}
	if buf.Len() != 0 {
		t.Fatalf("rejected id wrote %d bytes", buf.Len())
	}

	// A character the CA accepts but that is unsafe in the installer scripts
	// must also be refused.
	if err := st.SaveInstance(ctx, store.InstanceRecord{
		ID: "bad id", Name: "bad", Engine: "sqlserver", Host: "h", Port: 1433,
	}); err != nil {
		t.Fatalf("seed unsafe instance: %v", err)
	}
	buf.Reset()
	if _, err := PrepareAgent(ctx, st, authority, opts, "bad id", &buf); err == nil {
		t.Fatal("shell-unsafe id accepted")
	}
	if got, lerr := st.ListCertificates(ctx, "bad id"); lerr != nil || len(got) != 0 {
		t.Fatalf("shell-unsafe id left registry entries %+v (err %v)", got, lerr)
	}
	if buf.Len() != 0 {
		t.Fatalf("rejected id wrote %d bytes", buf.Len())
	}

	buf.Reset()
	if _, err := PrepareAgent(ctx, st, authority, opts, "", &buf); err == nil {
		t.Fatal("empty id accepted")
	}
	if buf.Len() != 0 {
		t.Fatalf("rejected empty id wrote %d bytes", buf.Len())
	}
}

func TestPrepareAgentUnknownInstance(t *testing.T) {
	st := newFactoryStore(t)
	authority := newTestCA(t)
	var buf bytes.Buffer
	_, err := PrepareAgent(context.Background(), st, authority, Options{
		GRPCAdvertiseAddr: "https://controld.example:9443",
		AgentBinary:       fakeAgentBinary,
		MasterKey:         prepKey,
	}, "missing", &buf)
	if err == nil {
		t.Fatal("unknown instance accepted")
	}
	if buf.Len() != 0 {
		t.Fatalf("unknown instance wrote %d bytes", buf.Len())
	}
}

func bundleScripts(t *testing.T) (systemd, windows string) {
	t.Helper()
	st := newFactoryStore(t)
	registerTestInstance(t, st, "inst-01")
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), Options{
		GRPCAdvertiseAddr: "https://controld.example:9443",
		AgentBinary:       fakeAgentBinary,
		MasterKey:         prepKey,
	}, "inst-01", &buf); err != nil {
		t.Fatal(err)
	}
	e := readZip(t, buf.Bytes())
	return string(e["install-systemd.sh"]), string(e["install-windows.ps1"])
}

func TestSystemdInstallerRestartsService(t *testing.T) {
	sh, _ := bundleScripts(t)
	if !strings.Contains(sh, `systemctl restart "$SERVICE_NAME.service"`) {
		t.Fatal("systemd installer does not restart the service")
	}
	if !strings.Contains(sh, `systemctl enable "$SERVICE_NAME.service"`) {
		t.Fatal("systemd installer does not enable the service")
	}
	if strings.Contains(sh, "enable --now") {
		t.Fatal("enable --now would not pick up a new binary on re-run")
	}
}

func TestSystemdInstallerConfigAndCheck(t *testing.T) {
	sh, _ := bundleScripts(t)
	if strings.Contains(sh, "agent-flags") {
		t.Fatal("systemd installer still references agent-flags.txt")
	}
	if !strings.Contains(sh, `install -m 0600 -o "$SERVICE_USER" -g "$SERVICE_USER" "$BUNDLE_DIR/agent.conf"`) {
		t.Fatal("agent.conf is not installed with mode 0600")
	}
	if !strings.Contains(sh, "--check)") || !strings.Contains(sh, "--config") {
		t.Fatal("systemd installer lacks --check handling")
	}
	if strings.Index(sh, "\"$BUNDLE_DIR/$BINARY_NAME\" --config") > strings.Index(sh, "systemctl daemon-reload") {
		t.Fatal("--check must run before the service is registered")
	}
}

func TestWindowsInstallerHardening(t *testing.T) {
	_, ps := bundleScripts(t)
	idx := func(s string) int {
		i := strings.Index(ps, s)
		if i < 0 {
			t.Fatalf("script missing %q", s)
		}
		return i
	}
	aclDir := idx("icacls $InstallDir /inheritance:r")
	if !strings.Contains(ps, "*S-1-5-18:(OI)(CI)F") || !strings.Contains(ps, "*S-1-5-32-544:(OI)(CI)F") {
		t.Fatal("directory ACL does not grant only SYSTEM and Administrators")
	}
	if first := idx("Copy-Item"); aclDir > first {
		t.Fatal("directory ACL is applied after the first copy (key exposed)")
	}
	if idx("Stop-Service") > idx("Copy-Item") {
		t.Fatal("service is not stopped before copying the binary")
	}
	if !strings.Contains(ps, "sc.exe failure $ServiceName") || !strings.Contains(ps, "restart/") {
		t.Fatal("service recovery is not configured")
	}
	// Every native call is followed by an exit-code check.
	native := 0
	for _, l := range strings.Split(ps, "\n") {
		l = strings.TrimSpace(l)
		if strings.HasPrefix(l, "sc.exe ") || strings.HasPrefix(l, "icacls ") {
			native++
		}
	}
	checks := strings.Count(ps, "$LASTEXITCODE -ne 0")
	if checks < native {
		t.Fatalf("%d native calls but only %d exit-code checks", native, checks)
	}
	if !strings.Contains(ps, "agent.conf") || !strings.Contains(ps, "--config") {
		t.Fatal("windows installer does not pass --config agent.conf")
	}
	if idx("icacls (Join-Path $InstallDir 'agent.conf')") > idx("sc.exe create") {
		t.Fatal("agent.conf is not ACL-restricted before the service is created")
	}
	if idx("--check") > idx("sc.exe create") || !strings.Contains(ps, "[switch]$Check") {
		t.Fatal("-Check step must run the agent with --check before registering the service")
	}
	if idx("Write-Host") < idx("sc.exe start") {
		t.Fatal("success printed before service start")
	}
	if strings.Contains(ps, "-ErrorAction SilentlyContinue\n    sc.exe") {
		t.Fatal("stop errors swallowed")
	}
}

func TestPrepareAgentReservedBinaryNamesCaseInsensitive(t *testing.T) {
	st := newFactoryStore(t)
	registerTestInstance(t, st, "inst-01")
	for _, name := range []string{"CLIENT.KEY", "Ca.Crt", "readme.txt", "README.TXT", "Install-Systemd.sh", "audit-buffer.dat", "AUDIT-BUFFER.DAT"} {
		var buf bytes.Buffer
		_, err := PrepareAgent(context.Background(), st, newTestCA(t), Options{
			GRPCAdvertiseAddr: "https://controld.example:9443",
			AgentBinary:       fakeAgentBinary,
			MasterKey:         prepKey,
			AgentBinaryName:   name,
		}, "inst-01", &buf)
		if err == nil {
			t.Errorf("reserved name %q accepted", name)
		}
		if buf.Len() != 0 {
			t.Errorf("reserved name %q wrote output", name)
		}
	}
}

func TestPrepareAgentRejectsBadPorts(t *testing.T) {
	st := newFactoryStore(t)
	registerTestInstance(t, st, "inst-01")
	for _, addr := range []string{
		"https://controld.example:0", "https://controld.example:65536",
		"https://controld.example:99999", "https://controld.example:abc",
		"https://controld.example",
	} {
		var buf bytes.Buffer
		_, err := PrepareAgent(context.Background(), st, newTestCA(t), Options{
			GRPCAdvertiseAddr: addr,
			AgentBinary:       fakeAgentBinary,
			MasterKey:         prepKey,
		}, "inst-01", &buf)
		if err == nil {
			t.Errorf("addr %q accepted", addr)
		}
		if buf.Len() != 0 {
			t.Errorf("addr %q wrote output", addr)
		}
	}
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), Options{
		GRPCAdvertiseAddr: "https://controld.example:65535",
		AgentBinary:       fakeAgentBinary,
		MasterKey:         prepKey,
	}, "inst-01", &buf); err != nil {
		t.Errorf("port 65535 rejected: %v", err)
	}
}

func TestAgentConfDefaultedKeysNeverEmpty(t *testing.T) {
	st := newFactoryStore(t)
	registerTestInstance(t, st, "inst-01")
	var buf bytes.Buffer
	if _, err := PrepareAgent(context.Background(), st, newTestCA(t), prepOpts("https://controld.example:9443"), "inst-01", &buf); err != nil {
		t.Fatal(err)
	}
	conf := parseConf(t, readZip(t, buf.Bytes())["agent.conf"])
	for k, want := range map[string]string{
		"BUFFER_MAX_MB": "64", "POLL_SECONDS": "5", "START_FROM": "now",
		"SQL_PORT": "1433", "SQL_TRUST_CERT": "true",
	} {
		if conf[k] == "" {
			t.Errorf("%s rendered empty", k)
		}
		if conf[k] != want {
			t.Errorf("%s = %q, want %q", k, conf[k], want)
		}
	}
}

func TestAgentConfSQLPortFallsBackTo1433(t *testing.T) {
	conf, err := agentConf(agentConfig{advertiseAddr: "https://c:1", tlsDomain: "c"},
		store.InstanceRecord{ID: "p0"}, prepKey)
	if err != nil {
		t.Fatal(err)
	}
	if got := parseConf(t, conf)["SQL_PORT"]; got != "1433" {
		t.Fatalf("SQL_PORT = %q, want 1433", got)
	}
}

func TestQuoteConfValue(t *testing.T) {
	for _, tc := range []struct{ in, want string }{
		{"ab#cd", "ab#cd"},
		{"ab #cd", `"ab #cd"`},
		{"ab\t#cd", "\"ab\t#cd\""},
		{" lead", `" lead"`},
		{"trail ", `"trail "`},
		{`"q"`, `""q""`},
		{"plain", "plain"},
		{"", ""},
	} {
		t.Run(tc.in, func(t *testing.T) {
			if got := quoteConfValue(tc.in); got != tc.want {
				t.Fatalf("quoteConfValue(%q) = %q, want %q", tc.in, got, tc.want)
			}
		})
	}
	line, err := confLine("SQL_PASSWORD", "a #b")
	if err != nil || line != "SQL_PASSWORD=\"a #b\"\n" {
		t.Fatalf("confLine = %q, %v", line, err)
	}
}

func TestPrepareRecordsClientCertificateInRegistry(t *testing.T) {
	st := newFactoryStore(t)
	authority := newTestCA(t)
	ctx := context.Background()
	registerTestInstance(t, st, "reg-1")
	opts := prepOpts("https://controld.example:9443")

	var bundle bytes.Buffer
	if _, err := PrepareAgent(ctx, st, authority, opts, "reg-1", &bundle); err != nil {
		t.Fatal(err)
	}
	bundleCert := parseClientCert(t, readZip(t, bundle.Bytes())["client.crt"])
	var installer bytes.Buffer
	if _, err := PrepareInstaller(ctx, st, authority, opts, "reg-1", OSLinux, &installer); err != nil {
		t.Fatal(err)
	}

	got, err := st.ListCertificates(ctx, "reg-1")
	if err != nil || len(got) != 2 {
		t.Fatalf("registry = %+v err %v, want 2 entries (bundle + installer)", got, err)
	}
	found := false
	for _, c := range got {
		if c.Kind != store.CertKindClient || !c.RevokedAt.IsZero() {
			t.Errorf("unexpected entry %+v", c)
		}
		found = found || c.Serial == ca.SerialHex(bundleCert)
	}
	if !found {
		t.Fatalf("bundle certificate serial %s not in registry %+v", ca.SerialHex(bundleCert), got)
	}
}

func TestAgentConfNamedInstanceNeedsAnExplicitPort(t *testing.T) {
	cfg := agentConfig{advertiseAddr: "https://c:1", tlsDomain: "c"}

	withPort, err := agentConf(cfg, store.InstanceRecord{ID: "n1", Host: `DB01\INST1`, Port: 50123}, prepKey)
	if err != nil {
		t.Fatal(err)
	}
	got := parseConf(t, withPort)
	if got["SQL_HOST"] != `DB01\INST1` || got["SQL_PORT"] != "50123" {
		t.Fatalf("named instance with port: SQL_HOST=%q SQL_PORT=%q", got["SQL_HOST"], got["SQL_PORT"])
	}

	noPort, err := agentConf(cfg, store.InstanceRecord{ID: "n2", Host: `DB01\INST2`}, prepKey)
	if err != nil {
		t.Fatal(err)
	}
	got = parseConf(t, noPort)
	if got["SQL_PORT"] != "" {
		t.Fatalf("named instance without port must not default to 1433, got SQL_PORT=%q", got["SQL_PORT"])
	}
	if !strings.Contains(string(noPort), "set SQL_PORT to the TCP port of the named instance") {
		t.Fatalf("agent.conf lacks the SQL_PORT note:\n%s", noPort)
	}

	plain, err := agentConf(cfg, store.InstanceRecord{ID: "n3", Host: "db01"}, prepKey)
	if err != nil {
		t.Fatal(err)
	}
	if got := parseConf(t, plain)["SQL_PORT"]; got != "1433" {
		t.Fatalf("default instance keeps port 1433, got %q", got)
	}
}
