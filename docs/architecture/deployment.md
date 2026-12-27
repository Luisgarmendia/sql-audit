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
  - desktop/src/api.rs
  - desktop/src/app/server_settings.rs
  - agent/crates/agent-bin/src/*.rs
verified: f37c951
status: current
---

# Deployment

The platform ships two ways from the same Go daemon: a modular Windows installer whose roles
install a full host (`full`, including desktop/TUI), a headless server (`server`), or only
the desktop client on an operator workstation (`client`), or `controld install-service` on a
Linux host, which writes a systemd unit (`control-plane/internal/svc/platform_unix.go`).
Full/Server installs choose a portal publication mode: `local` (loopback HTTP), `direct`
(`controld` HTTPS with a staged PEM certificate/key) or `iis` (IIS terminates HTTPS with an
IIS/Windows-store certificate and reverse-proxies to loopback `controld`).
Agents are provisioned per SQL Server from the running control plane and installed on the
database server (`control-plane/internal/factory`). The remote server + workstation
procedure is in [Remote deployment](../operations/remote-deployment.md).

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
        setup["Setup stub<br/>roles: full, server, client<br/>portal modes: local, direct, iis"]
        iis["IIS reverse proxy :443 HTTPS<br/>(portal mode iis, IIS/Windows-store cert)"]
        svc["Service SqlAuditPlatformControl<br/>(systemd: sql-audit-platform.service)"]
        controld["controld<br/>gRPC :9443, HTTP loopback :8080<br/>or HTTPS :443 direct"]
        data[("DATA_DIR<br/>controld.db, CA, master key, admin.token,<br/>portal-tls.* (direct), iis-site (iis)")]
        setup -->|"full/server: controld install-service"| svc
        setup -.->|"iis mode: site/pool/binding + ARR"| iis
        iis -->|"HTTP 127.0.0.1:8080"| controld
        svc --> controld
        controld --> data
    end
    subgraph dbserver["Database server"]
        agent["Service SqlAuditPlatformAgent"]
        conf["agent.conf + client.crt/key + ca.crt"]
        agent --> conf
    end
    desk["sql-audit-desktop.exe<br/>(operator console, full/client)"]
    installer --> setup
    controld -->|"generated bundle / installer"| agent
    agent -->|"gRPC + mTLS"| controld
    desk -->|"HTTPS /api via IIS (iis)"| iis
    desk -->|"loopback HTTP or HTTPS :443 direct"| controld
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
| IIS site / app pool (Windows, portal mode `iis`) | site `SQL Audit Platform`, pool `SQL Audit Platform Pool`, physical directory `<data-dir>\iis-site` | anonymous authentication, `IIS_IUSRS` read; HTTPS binding `*:<port>:<public-host>` with SNI | `desktop/src/bin/platform_setup/iis.rs`, `plan.rs` (`IIS_SITE_NAME`, `IIS_SITE_DIR_NAME`, `IIS_POOL_SUFFIX`) |

`--data-dir`/`CONTROLD_DATA_DIR` and `--db-path`/`CONTROLD_DB_PATH` override the paths
(`control-plane/internal/config/config.go`). The Windows service data directory is also the
one `controld issue-agent` uses by default (`control-plane/cmd/controld/main.go` `issueAgent`).

## Addresses and TLS

| Setting | Default | Notes | Source |
|---|---|---|---|
| gRPC listen | `127.0.0.1:9443` (foreground), `0.0.0.0:9443` (service) | Agent-facing mTLS endpoint | `control-plane/internal/config/config.go:105`; `control-plane/internal/svc/plan.go:28` |
| HTTP listen | `127.0.0.1:8080` | JSON API plus embedded web UI; in portal mode `iis` it stays loopback HTTP as the IIS backend | `control-plane/internal/config/config.go:106`; `control-plane/internal/svc/plan.go:26` |
| Portal publication mode | `local` | Setup `PORTAL_MODE`: `local` (loopback HTTP), `direct` (`controld` HTTPS with staged PEM cert/key at `<data-dir>/portal-tls.crt`/`.key`) or `iis` (IIS owns HTTPS :443 with an IIS/Windows-store certificate and reverse-proxies all paths to `http://127.0.0.1:<port>/{R:1}`; `controld` gets no TLS flags and `--http-hosts` includes the public host) | `desktop/src/bin/platform_setup/plan.rs:PortalMode`; `desktop/src/bin/platform_setup/iis.rs` |
| Advertise address | `https://<host>:<grpc-port>` | Must be an `https://host:port` URL; passed to agents as `CONTROLD_ADDR` | `control-plane/internal/config/config.go` `DeriveAdvertiseAddr`, `ValidateAdvertiseAddr` |
| mTLS server files | `<data-dir>/server.crt`, `server.key`, `ca.crt` | `--tls-cert`, `--tls-key`, `--tls-ca` override | `control-plane/internal/config/config.go` `load` |
| HTTP TLS | off | Direct mode only: `--http-tls-cert`/`--http-tls-key`; a non-loopback HTTP bind refuses to start without them, and an invalid initial pair fails startup. Served through `api.PortalTLS`/`tls.Config.GetCertificate`; changed files hot-reload (15 s background poll plus handshake stat check at most once per second, mtime+size), keeping the previous certificate on an invalid/partial replacement. The Windows installer stages the portal pair from `HTTP_TLS_CERT`/`HTTP_TLS_KEY` (PEM chain or DER certificate converted to PEM; key PEM) at `<data-dir>/portal-tls.crt` and `<data-dir>/portal-tls.key` (restricted key ACL; rollback on copy/ACL failure) and passes those managed paths to `install-service`; IIS mode rejects these keys and leaves TLS termination to IIS | `control-plane/internal/config/config.go` `ValidateHTTPConfig`; `control-plane/internal/api/portal_tls.go`; `desktop/src/bin/platform_setup/core.rs:prepare_http_tls_config`; `desktop/src/bin/platform_setup/plan.rs` `install_service_args` |
| HTTP Host allowlist | loopback only | `--http-hosts` adds names/IPs; the Windows installer also appends the non-loopback `PUBLIC_URL` host (including the IIS public host); other `Host` headers get `403 host not allowed` | `control-plane/internal/api/handler.go` `requireAllowedHosts`; `desktop/src/bin/platform_setup/plan.rs` `effective_http_hosts` |
| Windows firewall | inbound TCP on the gRPC port, plus the portal port when applicable | gRPC rule `SQL Audit Platform agents (gRPC <port>)`; portal rule `SQL Audit Platform portal (HTTPS\|HTTP <port>)` added by the setup when elevated for a non-loopback Direct bind or, in IIS mode, the public HTTPS port (443 by default even though `HTTP_ADDR` is loopback) | `control-plane/internal/svc/plan.rs` `FirewallRuleNameForPort`; `desktop/src/bin/platform_setup/plan.rs` `firewall_rule_for_bind`, `portal_firewall_rule` |

The portal TLS certificate is served by the live `api.PortalTLS` holder: admin-only
`GET/PUT /api/settings/tls` reports its metadata (or `managed:false` when controld does not
terminate TLS) and atomically replaces the configured files and live holder (new key `0600`
on Unix, existing modes preserved, rollback on failure, key never logged or returned).
Existing direct installs configured with custom `--http-tls-cert`/`--http-tls-key` paths keep
hot-reloading those paths in place. No database setting or migration is involved.

The agent-facing channel is always mTLS unless the explicit `--insecure` development flag is
set; `--insecure` serves plaintext gRPC without agent authentication
(`control-plane/internal/config/config.go`, `control-plane/cmd/controld/main.go`). The HTTP
API protects `/api` with a bearer token; the static UI is public
(`control-plane/internal/api/handler.go` `NewHandler`).

IIS reverse-proxy topology (portal mode `iis`): IIS owns the public HTTPS binding
`*:<port>:<host>` with SNI and a certificate in the Windows `LocalMachine\My` store, and
rewrites every path to `http://127.0.0.1:<port>/{R:1}` on the loopback `controld` listener.
The installer preflights IIS, W3SVC, URL Rewrite, ARR, ownership and the certificate before
any change, creates an owned app pool (`No Managed Code`) and site with `web.config`,
enables ARR proxy with `preserveHostHeader=true` and `responseBufferLimit=0` (recording the
prior ARR values to restore on uninstall), opens the public HTTPS firewall port, and stores
ownership/ARR state in `<install-dir>\install-state.txt`. The certificate private key never
reaches `controld`; `GET /api/settings/tls` reports `managed:false` and certificate renewal
happens in IIS/the Windows store. Uninstall removes only installer-owned IIS objects and the
SSL binding it created, restores the prior ARR state, removes the IIS portal firewall rule
and leaves the certificate and unrelated IIS sites in place. Reinstalling an IIS install in
`local`/`direct` mode does not remove the old IIS objects.

The same HTTP listener serves `GET /api/stream`, the Server-Sent Events channel the web and
desktop consoles use for reactive updates. Its event hub is in-process and best-effort
(`control-plane/internal/stream`), which matches the single-node embedded deployment; it is
not shared across control-plane processes. If a reverse proxy sits in front of the API, it
must not buffer responses and must allow idle connections longer than the 20-second
heartbeat; the server sends `X-Accel-Buffering: no`, but honoring idle timeouts is up to the
proxy (IIS mode sets ARR `responseBufferLimit=0` for this). No additional port or firewall
rule is opened for the stream.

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
([tui-panel.md](../operations/tui-panel.md)), installed next to `sql-audit-desktop.exe` for
`full` and `client` roles; a running instance can block uninstall of the install directory.
The same binary is the hidden helper a desktop-initiated Windows host update starts to
reopen the console in the user session after the installer finishes
([apply a host update](../operations/release.md#apply-a-host-update)).

The setup stub accepts `/quiet`, `/role=full|server|client` (also `/server`, `/client`,
`ROLE=...`), `/installdir=<dir>`, `/datadir=<dir>`, `/extract=<dir>`, `/uninstall`,
`/keepdata`, `--lang`, and `KEY=VALUE` overrides for `HTTP_ADDR`, `GRPC_ADDR`, `INSTALL_DIR`,
`DATA_DIR`, `ADVERTISE_ADDR`, `LAUNCH`, `SERVER_URL`, `CA_CERT`, `PUBLIC_URL`,
`PORTAL_MODE` (`local|direct|iis` plus aliases), `IIS_SITE_NAME`, `IIS_CERT_THUMBPRINT`,
`HTTP_HOSTS` (`HTTP_TLS_HOSTS`), `HTTP_TLS_CERT`, `HTTP_TLS_KEY`, `CLIENT_CA_CERT` and
`PLATFORM_TIMEZONE` (`desktop/src/bin/platform_setup/args.rs`, `plan.rs`). Role behaviour
(`desktop/src/bin/platform_setup/core.rs`):

- `full` (default; legacy installs): service + agent factory + desktop + TUI; copies the
  admin token and writes `api-base.txt` and `server.conf` under
  `%APPDATA%\SQL Audit Platform`, creates shortcuts and the TUI `PATH` entry. In IIS mode it
  also provisions the IIS site/pool/binding and writes the IIS `PUBLIC_URL` to the local
  client configuration.
- `server`: service + agent factory in the data directory; the admin token stays in
  `<data-dir>\admin.token`; no desktop/TUI copies, shortcuts, `PATH` entry or `%APPDATA%`
  files. Portal fields validate and stage the certificate/key at
  `<data-dir>/portal-tls.crt` and `<data-dir>/portal-tls.key` (key ACL restricted, rollback on
  failure) in Direct mode and pass those managed paths plus `--http-hosts` to `install-service
  --http-addr`; a non-loopback bind requires TLS and an `https://` `PUBLIC_URL`; the setup
  opens the portal firewall port when elevated and applies `PLATFORM_TIMEZONE` best-effort
  after start. In IIS mode `HTTP_ADDR` must be loopback, no TLS flags are passed, the public
  host is added to `--http-hosts`, and the IIS site/pool/HTTPS binding/ARR/rewrite
  configuration is provisioned after service installation; the public HTTPS firewall port is
  opened. `PUBLIC_URL` is written to client outputs and not passed to `controld` as
  `--public-url`.
- `client`: desktop + TUI + shortcuts/commands only, with no service, data directory or
  admin token requirement; requires `SERVER_URL` (https remote, http loopback) and optional
  `CA_CERT` (copied to `server-ca.pem`), and writes `server.conf` and `api-base.txt`; it
  ignores the portal publication mode and records no IIS state.

The installed role is recorded in `install-role.txt`; an upgrade without an explicit role
keeps it and an explicit different role on an existing installation is rejected. During
install and upgrade, `full` and `client` write the effective URL (portal URL or
`SERVER_URL`) to `%APPDATA%\SQL Audit Platform\api-base.txt` and `server.conf`, next to the
copied `admin.token` for `full`. The desktop console and the TUI read them when no explicit
flag or environment URL is given; role-specific uninstall removes them. The end-to-end
remote procedure is in [Remote deployment](../operations/remote-deployment.md).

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

**Upgrade.** Run the new `sqlaudit-platform-setup-<version>.exe` (or `/quiet`). The recorded
role is preserved when no role is given (legacy installs default to `full`; a different
explicit role is rejected). For `full`/`server`, if the existing service belongs to this
installation, the installer stops and deletes it, copies the new binaries and recreates and
starts the service; the data directory contents are left in place (the installer only
creates the directory and re-applies its ACL) (`control-plane/internal/svc/platform_windows.go`
`installPlatform`, which checks `OwnsWindowsCommand` first). Direct HTTPS installs stage the
certificate/key at the managed `portal-tls.crt`/`portal-tls.key` paths and reapply the key
ACL; existing custom `--http-tls-cert`/`--http-tls-key` paths keep hot-reloading. IIS mode
upgrades read `<install-dir>\install-state.txt`, re-run preflight and update the owned
site/pool/certificate binding idempotently, preserving ARR settings. The installer also rewrites
`api-base.txt` and `server.conf` with the effective portal/server URL for `full` and
`client`. The agent is upgraded the same way from a freshly generated installer, or by
replacing the service through `agent-bin install`.

**Binary rollback.** Keep the data, remove the service, reinstall the previous version:

```text
sqlaudit-platform-setup-<previous>.exe /uninstall /keepdata
sqlaudit-platform-setup-<previous>.exe
```

> Inferred: the two-step sequence is the operational rollback; the setup stub has no
> rollback command of its own, it only uninstalls and installs.

`/uninstall /keepdata` calls `controld uninstall-service --data-dir <dir> --keep-data`
(`desktop/src/bin/platform_setup/plan.rs` `uninstall_service_args`) for `full` and `server`.
The setup branches by recorded role (`plan.rs` `uninstall_scope`): `full` also removes the
shortcuts, TUI `PATH` entry, `%APPDATA%` `admin.token`, `api-base.txt`, `server.conf` and
`server-ca.pem`; `server` leaves `%APPDATA%` untouched; `client` removes the shortcuts, TUI
`PATH` entry, `server.conf`, `server-ca.pem` and `api-base.txt` but leaves the data directory
and any local `admin.token`. Without `/keepdata`, `full` and `server` remove the data
directory, including the database, CA key, master key and admin token
(`control-plane/internal/svc/commands.go` `uninstallServiceWith`). With a recorded IIS
install state, `full`/`server` also remove only installer-owned IIS objects (owned site,
app pool, HTTP.sys SSL binding it created, `<DATA_DIR>\iis-site`), restore the recorded prior
ARR state and remove the IIS portal firewall rule, leaving the certificate in the Windows
store and unrelated IIS sites untouched; reinstalling an IIS install in `local`/`direct`
mode does not perform that cleanup. For Local/Direct installs the portal firewall rule is
not removed on uninstall.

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
- Whether the installer's `PUBLIC_URL` should also set `controld`'s `--public-url` for
  incident links, and whether the `server` role's `CLIENT_CA_CERT` should feed a trust store,
  are not decided today.
