package factory

import (
	"archive/tar"
	"bytes"
	"compress/gzip"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/ca"
	"github.com/sqlaudit/control-plane/internal/store"
)

// Installer payload layout shared with the setup stub: stub bytes, ZIP payload,
// then a 16-byte trailer (u64 little-endian payload length + installerMagic).
const installerMagic = "SQLAUDT1"

// Installer target operating systems.
const (
	OSWindows = "windows"
	OSLinux   = "linux"
)

// PrepareInstaller writes a self-contained installer for instanceID to w. For
// OSWindows it is opts.SetupStub + ZIP payload + trailer; for OSLinux a POSIX
// sh header followed by a tar.gz payload. Payload entry names are fixed. The
// SQL password only appears inside agent.conf.
func PrepareInstaller(ctx context.Context, st *store.Store, authority *ca.CA, opts Options, instanceID, osName string, w io.Writer) (BundleInfo, error) {
	if osName != OSWindows && osName != OSLinux {
		return BundleInfo{}, fmt.Errorf("prepare installer: unsupported os %q", osName)
	}
	if osName == OSWindows && len(opts.SetupStub) == 0 {
		return BundleInfo{}, errors.New("prepare installer: setup stub must not be empty")
	}
	opts.AgentBinaryName = "" // the payload uses its own fixed names
	m, err := prepareMaterial(ctx, st, authority, opts, instanceID, w)
	if err != nil {
		return BundleInfo{}, err
	}
	defer m.clear()

	binName := "agent-bin"
	if osName == OSWindows {
		binName = "agent-bin.exe"
	}
	entries := []archiveEntry{
		{binName, m.cfg.binary, 0o755},
		{confName, m.conf, 0o600},
		{"client.crt", m.certPEM, 0o644},
		{"client.key", m.keyPEM, 0o600},
		{"ca.crt", m.caPEM, 0o644},
		{"setup-sql-audit.sql", []byte(setupSQLAuditScript(m.inst, time.Now())), 0o644},
		{"README.txt", []byte(installerReadme(osName, m.cfg, m.inst.ID)), 0o644},
	}
	var out bytes.Buffer
	var files []string
	if osName == OSWindows {
		out.Write(opts.SetupStub)
		start := out.Len()
		if files, err = writeZip(&out, entries); err != nil {
			return BundleInfo{}, err
		}
		var trailer [16]byte
		binary.LittleEndian.PutUint64(trailer[:8], uint64(out.Len()-start))
		copy(trailer[8:], installerMagic)
		out.Write(trailer[:])
	} else {
		out.WriteString(linuxRunHeader(m.inst.ID))
		if files, err = writeTarGz(&out, entries); err != nil {
			return BundleInfo{}, err
		}
	}
	// Single write after everything succeeded: no truncated installer.
	_, werr := w.Write(out.Bytes())
	clear(out.Bytes())
	if werr != nil {
		return BundleInfo{}, fmt.Errorf("write installer: %w", werr)
	}
	return BundleInfo{InstanceID: m.inst.ID, Files: files}, nil
}

func writeTarGz(w io.Writer, entries []archiveEntry) ([]string, error) {
	gz := gzip.NewWriter(w)
	tw := tar.NewWriter(gz)
	files := make([]string, 0, len(entries))
	for _, e := range entries {
		if err := tw.WriteHeader(&tar.Header{Name: e.name, Mode: e.mode, Size: int64(len(e.data)), Typeflag: tar.TypeReg}); err != nil {
			return nil, fmt.Errorf("write installer entry %s: %w", e.name, err)
		}
		if _, err := tw.Write(e.data); err != nil {
			return nil, fmt.Errorf("write installer entry %s: %w", e.name, err)
		}
		files = append(files, e.name)
	}
	if err := tw.Close(); err != nil {
		return nil, fmt.Errorf("finish installer payload: %w", err)
	}
	if err := gz.Close(); err != nil {
		return nil, fmt.Errorf("finish installer payload: %w", err)
	}
	return files, nil
}

func installerReadme(osName string, cfg agentConfig, instanceID string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "SQL Audit Agent installer - instance %s\n", instanceID)
	b.WriteString("========================================\n\n")
	fmt.Fprintf(&b, "Endpoint: %s\n\n", cfg.advertiseAddr)
	if osName == OSWindows {
		b.WriteString("Install: double-click the setup (run as Administrator). It lets you review the\n")
		b.WriteString("variables, checks the connection and installs the service.\n")
		b.WriteString("Silent install: setup.exe /quiet KEY=VALUE ...   (overrides agent.conf values)\n")
		b.WriteString("Uninstall: agent-bin.exe uninstall\n\n")
	} else {
		b.WriteString("Install: sudo sh ./sqlaudit-agent-<id>.run [--quiet] [KEY=VALUE ...]\n")
		b.WriteString("It checks the configuration (agent-bin --check) and installs the service.\n")
		b.WriteString("--extract <dir> only unpacks the payload. Uninstall: agent-bin uninstall\n\n")
	}
	b.WriteString("Payload\n")
	b.WriteString("  agent.conf           all agent settings (holds the SQL password; keep secret)\n")
	b.WriteString("  client.crt/.key      mTLS identity of this agent (keep the key secret)\n")
	b.WriteString("  ca.crt               internal CA certificate the agent trusts\n")
	b.WriteString("  setup-sql-audit.sql  idempotent SQL Server audit setup (T-SQL)\n")
	b.WriteString("\nagent.conf variables\n")
	for _, v := range confVars {
		fmt.Fprintf(&b, "  %-15s %s\n", v.key, v.desc)
	}
	return b.String()
}

// linuxRunHeader is the POSIX sh self-extracting header. The tar.gz payload
// starts on the line after the __SQLAUDIT_PAYLOAD__ marker.
func linuxRunHeader(instanceID string) string {
	return `#!/bin/sh
# SQL Audit agent installer - instance ` + instanceID + `
# Usage: sh sqlaudit-agent-<id>.run [--quiet] [--extract DIR] [KEY=VALUE ...]
set -eu

QUIET=0
EXTRACT=
OVERRIDES=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --quiet) QUIET=1 ;;
        --extract)
            [ "$#" -ge 2 ] || { echo "--extract needs a directory" >&2; exit 2; }
            EXTRACT=$2; shift ;;
        [A-Z]*=*) OVERRIDES="$OVERRIDES
$1" ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

if [ -z "$EXTRACT" ] && [ "$(id -u)" -ne 0 ]; then
    echo "this installer must run as root" >&2
    exit 1
fi

if [ -n "$EXTRACT" ]; then
    DIR=$EXTRACT
    mkdir -p "$DIR"
else
    DIR=$(mktemp -d)
    trap 'rm -rf "$DIR"' EXIT
fi

SKIP=$(awk '/^__SQLAUDIT_PAYLOAD__$/ { print NR + 1; exit }' "$0")
tail -n +"$SKIP" "$0" | (cd "$DIR" && tar -xzf -)
chmod 0600 "$DIR/agent.conf" "$DIR/client.key"
chmod 0755 "$DIR/agent-bin"

# Apply KEY=VALUE overrides to agent.conf (values escaped for sed).
old_ifs=$IFS
IFS='
'
for kv in $OVERRIDES; do
    [ -n "$kv" ] || continue
    key=${kv%%=*}
    val=${kv#*=}
    case "$key" in
        *[!A-Z0-9_]*) echo "invalid variable name: $key" >&2; exit 2 ;;
    esac
    grep -q "^$key=" "$DIR/agent.conf" || { echo "unknown variable: $key" >&2; exit 2; }
    case "$val" in
        " "*|*" "|*" #"*|'"'*) val="\"$val\"" ;;
    esac
    esc=$(printf '%s' "$val" | sed -e 's/[\\&|]/\\&/g')
    sed -e "s|^$key=.*|$key=$esc|" "$DIR/agent.conf" > "$DIR/agent.conf.new"
    mv "$DIR/agent.conf.new" "$DIR/agent.conf"
    chmod 0600 "$DIR/agent.conf"
done
IFS=$old_ifs

if [ -n "$EXTRACT" ]; then
    echo "extracted to $DIR"
    exit 0
fi

cd "$DIR"
if [ "$QUIET" -eq 0 ]; then
    echo "Checking configuration and installing the SQL Audit agent..."
fi
./agent-bin --config agent.conf --check
./agent-bin install --config agent.conf
exit 0
__SQLAUDIT_PAYLOAD__
`
}
