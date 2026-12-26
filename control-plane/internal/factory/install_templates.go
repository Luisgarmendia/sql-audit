package factory

// Templates of the per-instance installers/uninstallers (see install_scripts.go).
//
// Migration of an older shared install of THE SAME instance id is ordered so a
// failure never loses the working agent: stop the legacy service (no delete) ->
// copy its state, never overwriting existing data of the new instance -> stage the
// new files, create and start the new service and confirm it runs -> only then
// delete the legacy service and its files. Any failure before that point removes
// the partial new install and restarts the legacy service. A legacy directory is
// detected by its agent.conf INSTANCE_ID (also when its service is already gone),
// so an interrupted migration finishes on re-run.

const systemdInstallTemplate = `#!/bin/sh
# Installs the SQL Audit agent of instance @ID@ as its own systemd service
# (@UNIT@.service). Other instances' services are never touched.
# Run as root from the extracted bundle directory.
# Usage: sh install-systemd.sh [--check]
#   --check  run the agent with --check first and abort on failure.
set -eu

CHECK=0
for arg in "$@"; do
    case "$arg" in
        --check) CHECK=1 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

BUNDLE_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SERVICE_USER=sqlaudit
INSTANCE_ID=@ID@
SERVICE_NAME=@UNIT@
INSTALL_DIR=@UNIX_DIR@
LEGACY_SERVICE_NAME=@LEGACY_UNIT@
LEGACY_INSTALL_DIR=@LEGACY_UNIX_DIR@
BINARY_NAME=@BIN_SH@
UNIT_FILE="/etc/systemd/system/$SERVICE_NAME.service"
LEGACY_UNIT_FILE="/etc/systemd/system/$LEGACY_SERVICE_NAME.service"
# UTF-8 BOM bytes; an agent.conf saved on Windows may start with them and use CRLF.
BOM=$(printf '\357\273\277')

if [ "$(id -u)" -ne 0 ]; then
    echo "install-systemd.sh must run as root" >&2
    exit 1
fi

# Prints the INSTANCE_ID declared by the agent.conf $1 (BOM, CRLF, quotes, comments tolerated).
conf_instance_id() {
    tr -d '\r' < "$1" | sed -n -e "1s/^$BOM//" -e 's/^[[:space:]]*INSTANCE_ID[[:space:]]*=[[:space:]]*//p' | head -n 1 | sed -e 's/[[:space:]]*#.*$//' -e 's/^"//' -e 's/"[[:space:]]*$//'
}

# Copies $1 to $2 creating only what is missing: existing files of the new instance
# are never overwritten (SKIPPED=1 records that one was kept) and directories merge.
SKIPPED=0
copy_missing() {
    if [ -L "$1" ] || [ -L "$2" ]; then
        SKIPPED=1
        return 0
    fi
    if [ -d "$1" ]; then
        mkdir -p "$2"
        chown "$SERVICE_USER:$SERVICE_USER" "$2"
        for child in "$1"/* "$1"/.[!.]*; do
            [ -e "$child" ] || continue
            copy_missing "$child" "$2/$(basename -- "$child")"
        done
    elif [ ! -e "$2" ]; then
        cp -p "$1" "$2"
        chown "$SERVICE_USER:$SERVICE_USER" "$2"
    else
        SKIPPED=1
    fi
}

# Validate the configuration before changing anything on this host.
if [ "$CHECK" -eq 1 ]; then
    chmod +x "$BUNDLE_DIR/$BINARY_NAME"
    if ! "$BUNDLE_DIR/$BINARY_NAME" --config "$BUNDLE_DIR/agent.conf" --check; then
        echo "agent --check failed; nothing was installed" >&2
        exit 1
    fi
fi

# Never replace a newer installed agent with an older one. The version is read from the
# binaries as data; neither is executed. A binary without the mark is older than any
# that has it.
agent_version() {
    if [ -f "$1" ] && [ ! -L "$1" ]; then
        LC_ALL=C grep -a -o 'sqlaudit-agent-version=v\{0,1\}[0-9][0-9A-Za-z.+-]*;' "$1" | head -n 1 | sed -e 's/^[^=]*=v\{0,1\}//' -e 's/[+;].*$//'
    fi
}
# Succeeds when version $1 is newer than $2 (a prerelease is older than its release).
is_newer() {
    awk -v a="$1" -v b="$2" 'function key(v, k) { split(v, k, /[.-]/); k[4] = index(v, "-") ? 0 : 1 }
        BEGIN { key(a, x); key(b, y); for (i = 1; i <= 4; i++) { if (x[i] + 0 > y[i] + 0) exit 0; if (x[i] + 0 < y[i] + 0) exit 1 } exit 1 }'
}
installed_version=$(agent_version "$INSTALL_DIR/$BINARY_NAME")
if [ -n "$installed_version" ]; then
    bundle_version=$(agent_version "$BUNDLE_DIR/$BINARY_NAME")
    if [ -z "$bundle_version" ] || is_newer "$installed_version" "$bundle_version"; then
        echo "the installed agent is version $installed_version, newer than this bundle (${bundle_version:-unknown}); nothing was changed" >&2
        exit 1
    fi
fi

if ! id -u "$SERVICE_USER" >/dev/null 2>&1; then
    useradd --system --home-dir "$INSTALL_DIR" --shell /usr/sbin/nologin "$SERVICE_USER"
fi

# Older bundles installed ONE shared service. It is migrated only when its
# agent.conf carries this same instance id; any other instance is left alone.
legacy_instance=
if [ -f "$LEGACY_INSTALL_DIR/agent.conf" ]; then
    legacy_instance=$(conf_instance_id "$LEGACY_INSTALL_DIR/agent.conf")
    if [ -z "$legacy_instance" ] && [ -f "$LEGACY_UNIT_FILE" ]; then
        echo "warning: $LEGACY_INSTALL_DIR/agent.conf has no INSTANCE_ID; the legacy $LEGACY_SERVICE_NAME service is left untouched" >&2
    fi
fi
MIGRATE=0
if [ -n "$legacy_instance" ] && [ "$legacy_instance" = "$INSTANCE_ID" ]; then
    MIGRATE=1
fi
LEGACY_HAS_UNIT=0
if [ -f "$LEGACY_UNIT_FILE" ]; then
    LEGACY_HAS_UNIT=1
fi

# Roll back on any failure until the new service is confirmed running.
DONE=0
LEGACY_STOPPED=0
CREATED_DIR=0
UNIT_CREATED=0
rollback() {
    set +e
    if [ "$UNIT_CREATED" -eq 1 ]; then
        systemctl stop "$SERVICE_NAME.service"
        systemctl disable "$SERVICE_NAME.service"
        rm -f "$UNIT_FILE"
        systemctl daemon-reload
    fi
    if [ "$CREATED_DIR" -eq 1 ]; then
        rm -rf "$INSTALL_DIR"
    fi
    if [ "$LEGACY_STOPPED" -eq 1 ]; then
        systemctl start "$LEGACY_SERVICE_NAME.service"
    fi
}
on_exit() {
    rc=$?
    if [ "$DONE" -ne 1 ]; then
        rollback
    fi
    exit "$rc"
}
trap on_exit EXIT

if [ ! -d "$INSTALL_DIR" ]; then
    CREATED_DIR=1
fi
if [ "$MIGRATE" -eq 1 ] && [ "$LEGACY_HAS_UNIT" -eq 1 ]; then
    echo "Migrating the existing $LEGACY_SERVICE_NAME service of instance $INSTANCE_ID to $SERVICE_NAME"
    LEGACY_STOPPED=1
    systemctl stop "$LEGACY_SERVICE_NAME.service"
fi
mkdir -p "$INSTALL_DIR"
if [ "$MIGRATE" -eq 1 ]; then
    for entry in "$LEGACY_INSTALL_DIR"/* "$LEGACY_INSTALL_DIR"/.[!.]*; do
        [ -e "$entry" ] || continue
        name=$(basename -- "$entry")
        case "$name" in
            "$BINARY_NAME"|agent.conf|client.crt|client.key|ca.crt) continue ;;
        esac
        copy_missing "$entry" "$INSTALL_DIR/$name"
    done
fi

install -m 0755 -o root -g root "$BUNDLE_DIR/$BINARY_NAME" "$INSTALL_DIR/$BINARY_NAME"
install -m 0644 -o root -g root "$BUNDLE_DIR/client.crt" "$INSTALL_DIR/client.crt"
install -m 0644 -o root -g root "$BUNDLE_DIR/ca.crt" "$INSTALL_DIR/ca.crt"
install -m 0600 -o "$SERVICE_USER" -g "$SERVICE_USER" "$BUNDLE_DIR/client.key" "$INSTALL_DIR/client.key"
install -m 0600 -o "$SERVICE_USER" -g "$SERVICE_USER" "$BUNDLE_DIR/agent.conf" "$INSTALL_DIR/agent.conf"
chown "$SERVICE_USER:$SERVICE_USER" "$INSTALL_DIR"
chmod 0750 "$INSTALL_DIR"

if [ ! -f "$UNIT_FILE" ]; then
    UNIT_CREATED=1
fi
cat > "$UNIT_FILE" <<'UNIT'
[Unit]
Description=SQL Audit Agent (instance @ID@)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=sqlaudit
Group=sqlaudit
WorkingDirectory=@UNIX_DIR@
ExecStart=@UNIX_DIR@/@BIN@ --config @UNIX_DIR@/@CONF@
Restart=always
RestartSec=5
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=@UNIX_DIR@

[Install]
WantedBy=multi-user.target
UNIT

systemctl daemon-reload
systemctl enable "$SERVICE_NAME.service"
systemctl restart "$SERVICE_NAME.service"
tries=0
until systemctl is-active --quiet "$SERVICE_NAME.service"; do
    tries=$((tries + 1))
    if [ "$tries" -gt 15 ]; then
        echo "$SERVICE_NAME did not become active" >&2
        exit 1
    fi
    sleep 1
done
# A first active is not enough: require the unit to stay active for a few seconds.
holds=0
while [ "$holds" -lt 4 ]; do
    sleep 1
    holds=$((holds + 1))
    if ! systemctl is-active --quiet "$SERVICE_NAME.service"; then
        echo "$SERVICE_NAME stopped within $holds seconds of starting" >&2
        exit 1
    fi
done
DONE=1

# The new service runs: only now is the legacy service and its old files removed.
if [ "$MIGRATE" -eq 1 ]; then
    if [ "$LEGACY_HAS_UNIT" -eq 1 ]; then
        systemctl disable "$LEGACY_SERVICE_NAME.service" || true
        rm -f "/etc/systemd/system/$LEGACY_SERVICE_NAME.service"
        systemctl daemon-reload
    fi
    for name in "$BINARY_NAME" agent.conf client.crt client.key ca.crt; do
        rm -f "$LEGACY_INSTALL_DIR/$name"
    done
    if [ "$SKIPPED" -eq 0 ]; then
        rm -rf "$LEGACY_INSTALL_DIR"
    else
        echo "note: some legacy state was kept because the new instance already had it; see $LEGACY_INSTALL_DIR"
    fi
fi

# The sqlaudit-agent command (sudo sqlaudit-agent console). Run from the bundle copy,
# which the service account cannot write. A failure never fails the installation.
chmod +x "$BUNDLE_DIR/$BINARY_NAME" || true
if ! "$BUNDLE_DIR/$BINARY_NAME" command install; then
    echo "warning: the sqlaudit-agent command was not created" >&2
fi
echo "SQL Audit agent installed and started as $SERVICE_NAME.service."
`

const systemdUninstallTemplate = `#!/bin/sh
# Removes ONLY the SQL Audit agent of instance @ID@ (@UNIT@.service and
# @UNIX_DIR@), plus an older shared @LEGACY_UNIT@ install when it belongs to this
# same instance. Other instances' services and directories are never touched.
# Run as root. Usage: sh uninstall-systemd.sh [--keep-data]
#   --keep-data  keep the buffer and cursor files in the install directory.
set -eu

KEEP_DATA=0
for arg in "$@"; do
    case "$arg" in
        --keep-data) KEEP_DATA=1 ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

INSTANCE_ID=@ID@
SERVICE_NAME=@UNIT@
INSTALL_DIR=@UNIX_DIR@
LEGACY_SERVICE_NAME=@LEGACY_UNIT@
LEGACY_INSTALL_DIR=@LEGACY_UNIX_DIR@
# UTF-8 BOM bytes; an agent.conf saved on Windows may start with them and use CRLF.
BOM=$(printf '\357\273\277')

if [ "$(id -u)" -ne 0 ]; then
    echo "uninstall-systemd.sh must run as root" >&2
    exit 1
fi

conf_instance_id() {
    tr -d '\r' < "$1" | sed -n -e "1s/^$BOM//" -e 's/^[[:space:]]*INSTANCE_ID[[:space:]]*=[[:space:]]*//p' | head -n 1 | sed -e 's/[[:space:]]*#.*$//' -e 's/^"//' -e 's/"[[:space:]]*$//'
}

remove_dir() {
    if [ -d "$1" ]; then
        if [ "$KEEP_DATA" -eq 1 ]; then
            find "$1" -mindepth 1 -maxdepth 1 ! -name 'audit-buffer.dat*' ! -name 'audit-buffer.tmp' -exec rm -rf {} +
            echo "Kept the buffer and cursor files in $1"
        else
            rm -rf "$1"
        fi
    fi
}

if [ -f "/etc/systemd/system/$SERVICE_NAME.service" ]; then
    systemctl stop "$SERVICE_NAME.service" || true
    systemctl disable "$SERVICE_NAME.service" || true
    rm -f "/etc/systemd/system/$SERVICE_NAME.service"
    systemctl daemon-reload
fi
remove_dir "$INSTALL_DIR"

# An older shared install is removed too, but only when it is this same instance.
legacy_instance=
if [ -f "$LEGACY_INSTALL_DIR/agent.conf" ]; then
    legacy_instance=$(conf_instance_id "$LEGACY_INSTALL_DIR/agent.conf")
fi
if [ -n "$legacy_instance" ] && [ "$legacy_instance" = "$INSTANCE_ID" ]; then
    if [ -f "/etc/systemd/system/$LEGACY_SERVICE_NAME.service" ]; then
        systemctl stop "$LEGACY_SERVICE_NAME.service" || true
        systemctl disable "$LEGACY_SERVICE_NAME.service" || true
        rm -f "/etc/systemd/system/$LEGACY_SERVICE_NAME.service"
        systemctl daemon-reload
    fi
    remove_dir "$LEGACY_INSTALL_DIR"
fi

# The command removes itself when no other agent is installed.
if [ -x /usr/bin/sqlaudit-agent ]; then
    /usr/bin/sqlaudit-agent command cleanup || echo "warning: the sqlaudit-agent command was not removed" >&2
fi
echo "SQL Audit agent of instance @ID@ removed ($SERVICE_NAME)."
`

const windowsInstallTemplate = `# Installs the SQL Audit agent of instance @ID@ as its own Windows service
# (@WIN_SERVICE@). Other instances' services are never touched.
# Run from an elevated PowerShell prompt in the extracted bundle directory.
# -Check runs the agent with --check first and aborts on failure.
param([switch]$Check)
$ErrorActionPreference = 'Stop'
$InstanceId = '@ID@'
$ServiceName = '@WIN_SERVICE@'
$DisplayName = 'SQL Audit Agent (@ID@)'
$InstallDir = Join-Path $env:ProgramFiles '@WIN_DIR@'
# The single shared service of older bundles; migrated only when it belongs to this instance.
$LegacyServiceName = '@LEGACY_WIN_SERVICE@'
$LegacyInstallDir = Join-Path $env:ProgramFiles '@LEGACY_WIN_DIR@'
$BundleDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$BinaryName = '@BIN@'
$InstallBinary = Join-Path $InstallDir $BinaryName
$InstallConf = Join-Path $InstallDir 'agent.conf'
$replaced = @($BinaryName, 'agent.conf', 'client.crt', 'client.key', 'ca.crt')

function Get-ConfInstanceId([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    foreach ($line in Get-Content -LiteralPath $Path) {
        if ($line -match '^\s*INSTANCE_ID\s*=\s*(.*?)\s*$') {
            return (($Matches[1] -replace '\s+#.*$', '').Trim('"'))
        }
    }
    return $null
}

# Copies the entries of $Source into $Destination creating only what is missing:
# existing data of the new instance is never overwritten and directories merge.
# Returns $true when an existing file was kept.
function Copy-MissingState([string]$Source, [string]$Destination, [string[]]$Skip) {
    $kept = $false
    foreach ($item in Get-ChildItem -LiteralPath $Source -Force) {
        if ($Skip -contains $item.Name) { continue }
        $target = Join-Path $Destination $item.Name
        if ($item.PSIsContainer) {
            if (-not (Test-Path -LiteralPath $target)) { New-Item -ItemType Directory -Path $target | Out-Null }
            if (Copy-MissingState $item.FullName $target @()) { $kept = $true }
        } elseif (-not (Test-Path -LiteralPath $target)) {
            [System.IO.File]::Copy($item.FullName, $target)
        } else {
            $kept = $true
        }
    }
    return $kept
}

# Validate the configuration before changing anything on this host.
if ($Check) {
    & (Join-Path $BundleDir $BinaryName) --config (Join-Path $BundleDir 'agent.conf') --check
    if ($LASTEXITCODE -ne 0) { throw "agent --check failed with exit code $LASTEXITCODE" }
}

# Never replace a newer installed agent with an older one. The version is read from the
# binaries as data; neither is executed. A binary without the mark is older than any
# that has it.
function Get-AgentVersion([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $text = [System.Text.Encoding]::GetEncoding(28591).GetString([System.IO.File]::ReadAllBytes($Path))
    $m = [regex]::Match($text, 'sqlaudit-agent-version=v?((\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z.-]+)?)(\+[0-9A-Za-z.-]+)?;')
    if (-not $m.Success) { return $null }
    $release = 1
    if ($m.Groups[5].Success) { $release = 0 }
    $key = [version]('{0}.{1}.{2}.{3}' -f $m.Groups[2].Value, $m.Groups[3].Value, $m.Groups[4].Value, $release)
    return @{ Text = $m.Groups[1].Value; Key = $key }
}
$installed = Get-AgentVersion $InstallBinary
if ($installed) {
    $bundled = Get-AgentVersion (Join-Path $BundleDir $BinaryName)
    if (-not $bundled -or $installed.Key -gt $bundled.Key) {
        throw "the installed agent is version $($installed.Text), newer than this bundle; nothing was changed"
    }
}
# end of the version guard

# Stop and remove only THIS instance's previous service so the binary can be replaced.
if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
    Stop-Service -Name $ServiceName -Force
    sc.exe delete $ServiceName | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe delete failed with exit code $LASTEXITCODE" }
    Start-Sleep -Seconds 2
}

# An older shared install is migrated only when its agent.conf declares THIS instance
# id (case-sensitive), whether or not its service still exists (interrupted migration).
$legacyService = Get-Service -Name $LegacyServiceName -ErrorAction SilentlyContinue
$legacyInstance = Get-ConfInstanceId (Join-Path $LegacyInstallDir 'agent.conf')
if ($legacyService -and -not $legacyInstance) {
    Write-Warning "$LegacyInstallDir has no INSTANCE_ID in agent.conf: the legacy $LegacyServiceName service is left untouched"
}
$migrate = [bool]($legacyInstance -and ($legacyInstance -ceq $InstanceId))

$createdInstallDir = -not (Test-Path -LiteralPath $InstallDir)
$legacyStopped = $false
$newServiceCreated = $false
$keptState = $false
try {
    # Restrict the install directory to SYSTEM and Administrators BEFORE any
    # secret is copied into it.
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    icacls $InstallDir /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "icacls on install directory failed with exit code $LASTEXITCODE" }

    if ($migrate) {
        if ($legacyService) {
            Write-Output "Migrating the existing $LegacyServiceName service of instance $InstanceId to $ServiceName"
            $legacyStopped = $true
            Stop-Service -Name $LegacyServiceName -Force
        }
        $keptState = Copy-MissingState $LegacyInstallDir $InstallDir $replaced
    }

    Copy-Item (Join-Path $BundleDir $BinaryName) $InstallBinary -Force
    Copy-Item (Join-Path $BundleDir 'client.crt') $InstallDir -Force
    Copy-Item (Join-Path $BundleDir 'client.key') $InstallDir -Force
    Copy-Item (Join-Path $BundleDir 'ca.crt') $InstallDir -Force
    Copy-Item (Join-Path $BundleDir 'agent.conf') $InstallDir -Force

    # The private key and agent.conf (may hold the SQL password) are only readable
    # by SYSTEM and Administrators.
    icacls (Join-Path $InstallDir 'client.key') /inheritance:r /grant:r '*S-1-5-18:F' '*S-1-5-32-544:F' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "icacls on key file failed with exit code $LASTEXITCODE" }
    icacls (Join-Path $InstallDir 'agent.conf') /inheritance:r /grant:r '*S-1-5-18:F' '*S-1-5-32-544:F' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "icacls on agent.conf failed with exit code $LASTEXITCODE" }

    # Same command line as "agent-bin install": the service subcommand connects to the service manager.
    # The inner quotes are escaped for sc.exe; Legacy passing (the only mode of Windows
    # PowerShell) makes PowerShell 7 hand them over the same way.
    $PSNativeCommandArgumentPassing = 'Legacy'
    $binPath = '\"' + $InstallBinary + '\" service --config \"' + $InstallConf + '\"'

    $newServiceCreated = $true
    sc.exe create $ServiceName binPath= $binPath start= auto DisplayName= $DisplayName | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe create failed with exit code $LASTEXITCODE" }
    sc.exe failure $ServiceName reset= 86400 actions= restart/5000/restart/5000/restart/5000 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe failure failed with exit code $LASTEXITCODE" }
    # Also restart an agent that exits with an error on purpose (self-update, restart order).
    sc.exe failureflag $ServiceName 1 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe failureflag failed with exit code $LASTEXITCODE" }
    sc.exe start $ServiceName | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe start failed with exit code $LASTEXITCODE" }
    for ($i = 0; $i -lt 30; $i++) {
        if ((Get-Service -Name $ServiceName).Status -eq 'Running') { break }
        Start-Sleep -Seconds 1
    }
    if ((Get-Service -Name $ServiceName).Status -ne 'Running') { throw "service $ServiceName did not reach Running" }
    # A first Running is not enough: require the service to stay Running for a few seconds.
    for ($i = 0; $i -lt 4; $i++) {
        Start-Sleep -Seconds 1
        if ((Get-Service -Name $ServiceName).Status -ne 'Running') {
            throw "service $ServiceName stopped within $($i + 1) seconds of starting"
        }
    }
}
catch {
    # Undo the partial install and bring the legacy service back.
    $failure = $_
    if ($newServiceCreated) {
        Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
        & sc.exe delete $ServiceName | Out-Null
    }
    if ($createdInstallDir -and (Test-Path -LiteralPath $InstallDir)) {
        Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($legacyStopped) {
        Start-Service -Name $LegacyServiceName -ErrorAction SilentlyContinue
    }
    throw $failure
}

# The new service runs: only now is the legacy service and its old files removed.
if ($migrate) {
    if ($legacyService) {
        sc.exe delete $LegacyServiceName | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "sc.exe delete failed with exit code $LASTEXITCODE" }
    }
    foreach ($name in $replaced) { Remove-Item -LiteralPath (Join-Path $LegacyInstallDir $name) -Force -ErrorAction SilentlyContinue }
    if (-not $keptState) {
        Remove-Item -LiteralPath $LegacyInstallDir -Recurse -Force -ErrorAction SilentlyContinue
    } else {
        Write-Warning "Some legacy state was kept because the new instance already had it; see $LegacyInstallDir"
    }
}

# The sqlaudit-agent command (sqlaudit-agent console, and its Start menu entry). A
# failure never fails the installation.
try {
    & $InstallBinary command install
    if ($LASTEXITCODE -ne 0) { Write-Warning 'the sqlaudit-agent command was not fully created' }
} catch {
    Write-Warning "the sqlaudit-agent command was not created: $_"
}
Write-Host "SQL Audit agent installed and started as service $ServiceName."
`

const windowsUninstallTemplate = `# Removes ONLY the SQL Audit agent of instance @ID@ (service @WIN_SERVICE@
# and its install directory), plus an older shared @LEGACY_WIN_SERVICE@ install when
# it belongs to this same instance. Other instances' services and directories are
# never touched.
# Run from an elevated PowerShell prompt.
# -KeepData keeps the buffer and cursor files in the install directory.
param([switch]$KeepData)
$ErrorActionPreference = 'Stop'
$InstanceId = '@ID@'
$ServiceName = '@WIN_SERVICE@'
$InstallDir = Join-Path $env:ProgramFiles '@WIN_DIR@'
$LegacyServiceName = '@LEGACY_WIN_SERVICE@'
$LegacyInstallDir = Join-Path $env:ProgramFiles '@LEGACY_WIN_DIR@'

function Get-ConfInstanceId([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return $null }
    foreach ($line in Get-Content -LiteralPath $Path) {
        if ($line -match '^\s*INSTANCE_ID\s*=\s*(.*?)\s*$') {
            return (($Matches[1] -replace '\s+#.*$', '').Trim('"'))
        }
    }
    return $null
}

function Remove-InstanceDir([string]$Dir) {
    if (-not (Test-Path -LiteralPath $Dir)) { return }
    if ($KeepData) {
        Get-ChildItem -LiteralPath $Dir -Force | Where-Object { $_.Name -notlike 'audit-buffer.dat*' -and $_.Name -ne 'audit-buffer.tmp' } | Remove-Item -Recurse -Force
        Write-Host "Kept the buffer and cursor files in $Dir"
    } else {
        Remove-Item -LiteralPath $Dir -Recurse -Force
    }
}

if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
    Stop-Service -Name $ServiceName -Force
    sc.exe delete $ServiceName | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sc.exe delete failed with exit code $LASTEXITCODE" }
    Start-Sleep -Seconds 2
}
Remove-InstanceDir $InstallDir

# An older shared install is removed too, but only when it is this same instance (case-sensitive).
$legacyInstance = Get-ConfInstanceId (Join-Path $LegacyInstallDir 'agent.conf')
if ($legacyInstance -and ($legacyInstance -ceq $InstanceId)) {
    if (Get-Service -Name $LegacyServiceName -ErrorAction SilentlyContinue) {
        Stop-Service -Name $LegacyServiceName -Force
        sc.exe delete $LegacyServiceName | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "sc.exe delete failed with exit code $LASTEXITCODE" }
        Start-Sleep -Seconds 2
    }
    Remove-InstanceDir $LegacyInstallDir
}

# The command removes itself when no other agent is installed.
$AgentCommand = Join-Path $env:ProgramFiles 'SQL Audit Platform\bin\sqlaudit-agent.exe'
if (Test-Path -LiteralPath $AgentCommand) {
    try {
        & $AgentCommand command cleanup
        if ($LASTEXITCODE -ne 0) { Write-Warning 'the sqlaudit-agent command was not fully removed' }
    } catch {
        Write-Warning "the sqlaudit-agent command was not removed: $_"
    }
}
Write-Host "SQL Audit agent of instance @ID@ removed ($ServiceName)."
`
