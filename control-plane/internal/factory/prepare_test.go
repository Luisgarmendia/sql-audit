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
	if _, err := Register(context.Background(), st, testKey(t), in); err != nil {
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

func TestPrepareAgentBundle(t *testing.T) {
	st := newFactoryStore(t)
	authority := newTestCA(t)
	registerTestInstance(t, st, "inst-01")
	ctx := context.Background()

	const addr = "https://controld.example:9443"
	var buf bytes.Buffer
	info, err := PrepareAgent(ctx, st, authority, Options{
		GRPCAdvertiseAddr: addr,
		AgentBinary:       fakeAgentBinary,
	}, "inst-01", &buf)
	if err != nil {
		t.Fatalf("prepare agent: %v", err)
	}
	if info.InstanceID != "inst-01" {
		t.Fatalf("bundle instance id = %q", info.InstanceID)
	}
	wantNames := []string{
		"agent-bin", "client.crt", "client.key", "ca.crt", "agent-flags.txt",
		"install-systemd.sh", "install-windows.ps1", "README.txt",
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

	wantFlags := "--controld-addr https://controld.example:9443 --instance-id inst-01 " +
		"--tls-cert client.crt --tls-key client.key --tls-ca ca.crt " +
		"--tls-domain controld.example --buffer-path audit-buffer.dat\n"
	if string(entries["agent-flags.txt"]) != wantFlags {
		t.Fatalf("agent-flags.txt:\n got %q\nwant %q", entries["agent-flags.txt"], wantFlags)
	}
	flags := strings.TrimSuffix(wantFlags, "\n")

	systemd := string(entries["install-systemd.sh"])
	for _, want := range []string{
		"ExecStart=/opt/sqlaudit-agent/agent-bin " + flags,
		"systemctl enable", "client.key", "0600", "User=sqlaudit",
	} {
		if !strings.Contains(systemd, want) {
			t.Errorf("install-systemd.sh missing %q:\n%s", want, systemd)
		}
	}
	windows := string(entries["install-windows.ps1"])
	for _, want := range []string{
		"sc.exe create", "binPath=", "agent-bin",
		"--controld-addr https://controld.example:9443",
		"--instance-id inst-01",
		"client.key",
	} {
		if !strings.Contains(windows, want) {
			t.Errorf("install-windows.ps1 missing %q:\n%s", want, windows)
		}
	}
	readme := string(entries["README.txt"])
	for _, want := range []string{"inst-01", "agent-flags.txt", addr} {
		if !strings.Contains(readme, want) {
			t.Errorf("README.txt missing %q:\n%s", want, readme)
		}
	}

	// S13: the SQL password must never be embedded in the bundle.
	for name, data := range entries {
		if bytes.Contains(data, []byte(testPassword)) {
			t.Errorf("bundle entry %s leaks the SQL password", name)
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
	if !strings.Contains(err.Error(), "identity") {
		t.Fatalf("error does not surface the CA identity error: %v", err)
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
	}, "inst-01", &buf); err != nil {
		t.Errorf("port 65535 rejected: %v", err)
	}
}
