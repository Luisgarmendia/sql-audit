---
title: Deployment
owner: TBD
sources:
  - Makefile
  - control-plane/cmd/**/*.go
  - control-plane/internal/config/*.go
  - control-plane/internal/svc/*.go
  - control-plane/internal/factory/*.go
  - control-plane/internal/packhost/*.go
  - control-plane/internal/store/*.go
  - control-plane/internal/stream/**
  - control-plane/internal/api/stream.go
  - desktop/src/bin/**
  - agent/crates/agent-bin/src/*.rs
verified: 3de4b57
status: current
---

# Deployment

The platform ships two ways from the same Go daemon: a Windows host installer that registers
`controld` as a service and drops the desktop console and agent binaries on the host
(`Makefile` `host-installer`), or `controld install-service` on a Linux host, which writes a
systemd unit (`control-plane/internal/svc/platform_unix.go`). Agents are provisioned per SQL
Server from the running control plane and installed on the database server
(`control-plane/internal/factory`).

```mermaid
flowchart TB
    subgraph build["Build machine"]
        mk["make host-installer"]
        ph["packhost"]
        stub["sqlaudit-platform-setup.exe<br/>(setup stub)"]
        payload["Payload ZIP<br/>controld.exe, sql-audit-desktop.exe,<br/>sqlaudit-tui.exe,<br/>agent-bin/agent-bin.exe,<br/>agent-bin/sqlaudit-agent-setup.exe"]
        mk --> ph
        stub --> ph
        payload --> ph
        ph --> installer["dist/sqlaudit-platform-setup-&lt;version&gt;.exe<br/>+ .sha256 + .manifest.json"]
    end
    subgraph host["Control-plane host"]
        setup["Setup stub<br/>/quiet, /installdir, /datadir"]
        svc["Service SqlAuditPlatformControl<br/>(systemd: sql-audit-platform.service)"]
        controld["controld<br/>gRPC :9443, HTTP :8080"]
        data[("DATA_DIR<br/>controld.db, CA, master key, admin.token")]
        setup -->|"controld install-service"| svc
        svc --> controld
        controld --> data
    end
    subgraph dbserver["Database server"]
        agent["Service SqlAuditPlatformAgent"]
        conf["agent.conf + client.crt/key + ca.crt"]
        agent --> conf
    end
    desk["sql-audit-desktop.exe<br/>(operator console)"]
    installer --> setup
    controld -->|"generated bundle / installer"| agent
    agent -->|"gRPC + mTLS"| controld
    desk -->|"HTTP /api"| controld
```

## Where it runs

| Component | Default location | Identity | Source |
|---|---|---|---|
| `controld` binary (Windows) | `C:\Program Files\SQL Audit Platform\platform\controld.exe` | `SqlAuditPlatformControl` service | `control-plane/internal/svc/plan.go` `WindowsDefaultInstallDir`, `ServiceName` |
| `controld` binary (Linux) | `/opt/sql-audit-platform/platform/controld` | `sql-audit-platform.service` systemd unit | `control-plane/internal/svc/plan.go` `UnixDefaultInstallDir`, `UnitName` |
| Platform data directory (Windows) | `C:\ProgramData\SQL Audit Platform\platform` | ACL: SYSTEM and Administrators only | `control-plane/internal/svc/plan.go` `WindowsDefaultDataDir`; `ICACLSArgs` |
| Platform data directory (Linux) | `/var/lib/sql-audit-platform/platform` | mode `0700` | `control-plane/internal/svc/plan.go` `UnixDefaultDataDir`; `platform_unix.go` |
| Embedded database | `<data-dir>/controld.db` for the service; `controld.db` in the working directory for a foreground run | SQLite, WAL | `control-plane/internal/config/config.go` `load` (`serviceDB`); `control-plane/internal/store/store.go` `Open` |
| Agent installation (Windows) | `C:\Program Files\SQL Audit Platform\agent` | `SqlAuditPlatformAgent` service | `agent/crates/agent-bin/src/plan.rs` `WINDOWS_DEFAULT_DIR`, `SERVICE_NAME` |
| Agent installation (Linux) | `/opt/sql-audit-platform/agent` | `sqlaudit-platform-agent.service` | `agent/crates/agent-bin/src/plan.rs` `UNIX_DEFAULT_DIR`, `UNIT_NAME` |

`--data-dir`/`CONTROLD_DATA_DIR` and `--db-path`/`CONTROLD_DB_PATH` override the paths
(`control-plane/internal/config/config.go`). The Windows service data directory is also the
one `controld issue-agent` uses by default (`control-plane/cmd/controld/main.go` `issueAgent`).

## Addresses and TLS

| Setting | Default | Notes | Source |
|---|---|---|---|
| gRPC listen | `127.0.0.1:9443` (foreground), `0.0.0.0:9443` (service) | Agent-facing mTLS endpoint | `control-plane/internal/config/config.go:105`; `control-plane/internal/svc/plan.go:28` |
| HTTP listen | `127.0.0.1:8080` | JSON API plus embedded web UI | `control-plane/internal/config/config.go:106`; `control-plane/internal/svc/plan.go:26` |
| Advertise address | `https://<host>:<grpc-port>` | Must be an `https://host:port` URL; passed to agents as `CONTROLD_ADDR` | `control-plane/internal/config/config.go` `DeriveAdvertiseAddr`, `ValidateAdvertiseAddr` |
| mTLS server files | `<data-dir>/server.crt`, `server.key`, `ca.crt` | `--tls-cert`, `--tls-key`, `--tls-ca` override | `control-plane/internal/config/config.go` `load` |
| HTTP TLS | off | `--http-tls-cert`/`--http-tls-key`; a non-loopback HTTP bind refuses to start without them | `control-plane/internal/config/config.go` `ValidateHTTPConfig` |
| HTTP Host allowlist | loopback only | `--http-hosts` adds names/IPs; other `Host` headers get `403 host not allowed` | `control-plane/internal/api/handler.go` `requireAllowedHosts` |
| Windows firewall | inbound TCP on the gRPC port | Rule `SQL Audit Platform agents (gRPC <port>)` | `control-plane/internal/svc/plan.go` `FirewallRuleNameForPort` |

The agent-facing channel is always mTLS unless the explicit `--insecure` development flag is
set; `--insecure` serves plaintext gRPC without agent authentication
(`control-plane/internal/config/config.go`, `control-plane/cmd/controld/main.go`). The HTTP
API protects `/api` with a bearer token; the static UI is public
(`control-plane/internal/api/handler.go` `NewHandler`).

The same HTTP listener serves `GET /api/stream`, the Server-Sent Events channel the web and
desktop consoles use for reactive updates. Its event hub is in-process and best-effort
(`control-plane/internal/stream`), which matches the single-node embedded deployment; it is
not shared across control-plane processes. If a reverse proxy sits in front of the API, it
must not buffer responses and must allow idle connections longer than the 20-second
heartbeat; the server sends `X-Accel-Buffering: no`, but honoring idle timeouts is up to the
proxy. No additional port or firewall rule is opened for the stream.

## Host installer

`make host-installer` builds `controld.exe`, the desktop console, the TUI panel, the platform
and agent setup stubs and the release agent binary, then runs `packhost` (`Makefile`).
`packhost` writes:

- `dist/sqlaudit-platform-setup-<version>.exe` — the setup stub with a deterministic ZIP
  payload and a 16-byte trailer (`u64` little-endian payload length + `SQLAUPT1`)
  (`control-plane/internal/packhost/packhost.go` `Assemble`, `Trailer`)
- `.exe.sha256` and `.exe.manifest.json` (`control-plane/cmd/packhost/main.go`)

The payload contains `controld.exe`, `sql-audit-desktop.exe`, `sqlaudit-tui.exe`,
`agent-bin/agent-bin.exe` and `agent-bin/sqlaudit-agent-setup.exe` (`README.md`;
`control-plane/internal/packhost/packhost.go` `EntryNames`, `Collect`). `sqlaudit-tui.exe` is
the keyboard-only terminal triage panel for the console API
([tui-panel.md](../operations/tui-panel.md)), installed next to `sql-audit-desktop.exe`; a
running instance can block uninstall of the install directory. The same binary is the
hidden helper a desktop-initiated Windows host update starts to reopen the console in the
user session after the installer finishes ([apply a host update](../operations/release.md#apply-a-host-update)). The setup stub accepts `/quiet`, `/installdir=<dir>`, `/datadir=<dir>`,
`/extract=<dir>`, `/uninstall`, `/keepdata` and `KEY=VALUE` overrides for `HTTP_ADDR`,
`GRPC_ADDR`, `INSTALL_DIR`, `DATA_DIR`, `ADVERTISE_ADDR` and `LAUNCH`
(`desktop/src/bin/platform_setup/args.rs`). A `/quiet` install runs
`controld install-service` with the resolved paths (`desktop/src/bin/platform_setup/plan.rs`
`install_service_args`).

During install and upgrade the setup also writes the effective API base URL derived from
`HTTP_ADDR` (`plan.rs:console_url`, e.g. `http://127.0.0.1:8080` for the default plain-HTTP
service) to `%APPDATA%\SQL Audit Platform\api-base.txt`, next to the copied `admin.token`.
The desktop console and the TUI read it when no explicit flag or environment URL is given;
uninstall removes it.

## Service lifecycle

- `controld install-service` creates and starts the service: `sc.exe create
  SqlAuditPlatformControl binPath= ... start= auto` on Windows (`control-plane/internal/svc/plan.go`
  `SCreateArgs`) or a systemd unit on Linux (`SystemdUnit`). Windows recovery actions restart
  the service after 60 s, three times, with a 24-hour reset period
  (`control-plane/internal/svc/platform_windows.go` `configureAndStartService`).
  > Inferred: the Windows service runs as `LocalSystem`, because `SCreateArgs` passes no
  > `object=`/`obj=` account and SCM defaults to the LocalSystem account.
- `controld status` prints the service state, probes `GET /api/session` on the HTTP address and
  prints the admin token file path, never the token (`control-plane/internal/svc/commands.go`
  `Status`).
- `controld uninstall-service --data-dir <dir> [--keep-data]` stops and deletes the service or
  unit and, unless `--keep-data` is passed, removes the data directory
  (`control-plane/internal/svc/commands.go` `uninstallServiceWith`).

## Agent deployment

An agent is provisioned from an instance record:

1. `POST /api/instances` stores the SQL Server connection settings, with the SQL password
   encrypted at rest (`control-plane/internal/factory/register.go`).
2. `GET /api/instances/{id}/agent-bundle` returns the ZIP bundle and
   `GET /api/instances/{id}/agent-installer?os=windows|linux` the self-contained installer
   (`control-plane/internal/api/factory.go` `handleInstanceSub`).
3. The bundle carries the agent binary, `agent.conf`, `client.crt`, `client.key`, `ca.crt`,
   `setup-sql-audit.sql` and a README; the installer embeds the same material
   (`control-plane/internal/factory/installer.go` `PrepareInstaller`;
   `control-plane/internal/factory/prepare.go`).
4. `agent.conf` is generated with `CONTROLD_ADDR=<advertise addr>`, `INSTANCE_ID`,
   `TLS_CERT/TLS_KEY/TLS_CA`, `BUFFER_PATH`, `BUFFER_MAX_MB=64`, the SQL Server settings,
   `AUDIT_PATH`, `POLL_SECONDS=5`, `START_FROM=now` and `CATEGORIES`
   (`control-plane/internal/factory/prepare.go` `agentConf`).
5. The agent installer runs `agent-bin install --config <agent.conf> --install-dir <dir>`,
   which registers `SqlAuditPlatformAgent` / `sqlaudit-platform-agent.service`
   (`desktop/src/bin/setup/core.rs` `install_args`; `agent/crates/agent-bin/src/install.rs`
   `install`).

Without an instance record, `controld issue-agent --instance-id <id> --out <dir>` writes
`client.crt`, `client.key` and `ca.crt` for an existing instance and records the certificate
in the registry (`control-plane/cmd/controld/main.go` `issueAgent`).

## Upgrade and rollback

**Upgrade.** Run the new `sqlaudit-platform-setup-<version>.exe` (or `/quiet`). If the existing
service belongs to this installation, the installer stops and deletes it, copies the new
binaries and recreates and starts the service; the data directory contents are left in
place (the installer only creates the directory and re-applies its ACL)
(`control-plane/internal/svc/platform_windows.go` `installPlatform`, which checks
`OwnsWindowsCommand` first). The installer also rewrites `api-base.txt` with the effective
`HTTP_ADDR` of the installation. The agent is upgraded the same way from a freshly generated
installer, or by replacing the service through `agent-bin install`.

**Binary rollback.** Keep the data, remove the service, reinstall the previous version:

```text
sqlaudit-platform-setup-<previous>.exe /uninstall /keepdata
sqlaudit-platform-setup-<previous>.exe
```

> Inferred: the two-step sequence is the operational rollback; the setup stub has no
> rollback command of its own, it only uninstalls and installs.

`/uninstall /keepdata` calls `controld uninstall-service --data-dir <dir> --keep-data`
(`desktop/src/bin/platform_setup/plan.rs` `uninstall_service_args`). The setup also removes
`%APPDATA%\SQL Audit Platform\api-base.txt` along with the copied `admin.token`. Without
`/keepdata` the uninstall removes the data directory, including the database, CA key, master
key and admin token (`control-plane/internal/svc/commands.go` `uninstallServiceWith`).

**Data rollback.** Take an encrypted backup before upgrading (`POST /api/backup`, which returns
`sqlaudit-backup-<UTC yyyyMMdd-HHmmss>.sqlbackup`), then restore it with:

```text
controld restore-backup <file> --data-dir <dir> --force
```

The passphrase comes from `--passphrase-file`, then `CONTROLD_BACKUP_PASSPHRASE`, then a
no-echo prompt. Restore stages and fsyncs the files, moves the existing data directory to
`<dir>.pre-restore-<UTC yyyyMMdd-HHmmss>` (the path is printed) and renames the staged copy
into place; a wrong passphrase or a modified file fails before anything is written and the
original directory stays untouched (`control-plane/cmd/controld/restore.go`
`restoreEntries`, `restoreBackupCommand`). `--force` is required when
`<data-dir>/controld.db` already exists. After a restore, start or restart the service
(`restoreBackupCommand` prints the same next step).

## Open questions

- The host installer is a Windows executable; the supported Linux packaging path (beyond
  `controld install-service` and the generated agent installer) is not decided.
- No staging or production environment is documented; every deployment is a customer-hosted
  installation, and the environment matrix is TBD (owner: operations).
- Whether the setup stub should offer HTTP TLS or a non-loopback API during install is not
  decided: it passes no `--http-tls-cert`/`--http-tls-key`
  (`desktop/src/bin/platform_setup/plan.rs` `install_service_args`).
