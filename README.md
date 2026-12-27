<p align="center">
  <img src="brand/png/mark-128.png" width="112" height="112" alt="SQL Audit logo">
</p>

<h1 align="center">SQL Audit</h1>

<p align="center"><strong>Self-hosted, centralized SQL Server auditing.</strong><br>
A lightweight Rust agent on each database server ships audit events over mTLS gRPC to a Go control plane with embedded SQLite, web, native desktop and terminal consoles, alerting, signed evidence and encrypted backups. AD/LDAP directory login with optional TOTP MFA — no SSO service required.</p>

<p align="center">
  <a href="https://github.com/Luisgarmendia/sql-audit/actions/workflows/ci-linux.yml"><img src="https://github.com/Luisgarmendia/sql-audit/actions/workflows/ci-linux.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/Luisgarmendia/sql-audit/releases/latest"><img src="https://img.shields.io/github/v/release/Luisgarmendia/sql-audit" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux-informational" alt="Platforms: Windows and Linux">
</p>

<p align="center">
  <a href="README.es.md">Español</a> ·
  <a href="https://luisgarmendia.github.io/sql-audit/">Website</a> ·
  <a href="https://github.com/Luisgarmendia/sql-audit/releases/latest">Download</a> ·
  <a href="docs/README.md">Docs</a>
</p>

---

SQL Audit brings the SQL Server audit trail of a whole fleet into one place you run yourself. Each database server gets a small Rust agent that reads SQL Server audit files (`.sqlaudit`) and sys catalogs, buffers events on local disk and reports them over gRPC with mutual TLS. A single Go daemon (`controld`) stores everything in embedded SQLite, serves the API and web console, runs alarm rules, manages agent certificates through an internal CA and verifies integrity.

Built for DBAs and SQL Server security/compliance teams that want centralized auditing without sending audit data to a cloud service. Windows and Linux. MIT licensed. v1 targets Microsoft SQL Server.

## Screenshots

Real product captures (Spanish UI). The web captures come from a demo instance with no stored events or online agents yet, so some empty states and controls are visible; the desktop captures below use synthetic demo data.

<p align="center">
  <img src="docs/images/screenshots/dashboard.png" width="860" alt="SQL Audit dashboard with the attention band, integrity and delivery health, failed-login widgets and fleet panels">
</p>
<p align="center"><em>Dashboard: attention band, integrity and delivery health, failed-login and fleet panels.</em></p>

<p align="center">
  <img src="docs/images/screenshots/alarms.png" width="860" alt="SQL Audit alarms view showing incidents, configured rules, maintenance windows and the recommended alarm catalog">
</p>
<p align="center"><em>Alarms: incidents, configured rules, maintenance windows and the recommended alarm catalog.</em></p>

<p align="center">
  <img src="docs/images/screenshots/agents.png" width="860" alt="SQL Audit agents view with the registered agents table in its empty state">
</p>
<p align="center"><em>Agents: registered agent services and audit-health columns (empty state before the first agent checks in).</em></p>

<p align="center">
  <img src="docs/images/screenshots/integrity.png" width="860" alt="SQL Audit integrity view for an instance showing reconciliation, integrity seals and seal, export and verify actions">
</p>
<p align="center"><em>Integrity: per-instance reconciliation, integrity seals and the seal, export and verify actions.</em></p>

### Desktop console

Real captures of the native GPUI desktop console (`sql-audit-desktop`, Spanish UI, dark theme) with synthetic demo data on `SQL-DEV-01` and `SQL-PROD-01`. It is keyboard-driven and talks to the same HTTP API as the web console.

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-panel.png" alt="Native SQL Audit desktop console Panel view in dark theme with audit health, integrity and delivery cards, activity chart and demo events on SQL-DEV-01 and SQL-PROD-01">
      <br><em>Desktop Panel: 24 h overview, audit health and synthetic demo events.</em>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-audit.png" alt="Native SQL Audit desktop console audit log view with search, filters, category tabs and grouped demo events">
      <br><em>Desktop audit log: grouped table, search, filters and flat-view toggle.</em>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-alarms.png" alt="Native SQL Audit desktop console Alarms view with no open incidents and one enabled repeated-failed-login rule">
      <br><em>Desktop Alarms: one template rule enabled, recommended catalog available.</em>
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/screenshots/desktop-settings.png" alt="Native SQL Audit desktop console Settings view with a grouped rail for appearance, storage, backups, security and notification channels">
      <br><em>Desktop Settings: grouped rail for appearance, storage, backups, security and channels.</em>
    </td>
  </tr>
</table>

## Quick start

Download the latest release from [GitHub Releases](https://github.com/Luisgarmendia/sql-audit/releases/latest) and verify the `.sha256` files before running anything.

| Platform | Release artifact | What it is |
|---|---|---|
| Windows | `sqlaudit-platform-setup-<version>.exe` | Modular platform installer with roles **Full** (default), **Server** and **Client** (wizard or `/role=full\|server\|client`). Full installs `controld` as a Windows service plus the agent factory, desktop console, `sqlaudit-tui`, shortcuts and a ready local client configuration; Server installs only the service and agent factory for a headless host; Client installs only the desktop console and TUI for a remote workstation (`SERVER_URL`, optional `CA_CERT`, no service, data directory or admin token requirement). Full and Server choose a portal publication mode: **Local** (loopback HTTP), **Direct** (`controld` HTTPS, 443 default) or **IIS** reverse proxy HTTPS. Also includes `.sha256` and `.manifest.json`. |
| Linux amd64 | `sqlaudit-controld-<version>-linux-amd64.tar.gz` | Static `controld` daemon with the web console embedded. From the extracted directory, install it as a hardened systemd service with `sudo ./controld install-service`. |
| Linux amd64 | `sqlaudit-agent-<version>-linux-amd64.tar.gz` | Static `agent-bin` for database servers. From the extracted directory (next to its generated config bundle), install it as a hardened systemd service with `sudo ./agent-bin install --config ./agent.conf`. |

The release also publishes `latest.json` and `latest.json.sig`, the signed update descriptor used by the control plane.

After installation, read the [deployment guide](docs/operations/deploy-and-rollback.md) to register a SQL Server instance, generate its agent bundle or installer, and apply the generated audit scripts. For a Windows control-plane server with remote operator workstations, Direct HTTPS or IIS publishing, follow the [remote deployment runbook](docs/operations/remote-deployment.md).

- [Local setup](docs/operations/local-setup.md) — from a fresh clone to a running control plane, web UI, desktop console and agent on one machine.
- [Deploy and rollback](docs/operations/deploy-and-rollback.md) — installer, service lifecycle, agent provisioning, upgrade and rollback.
- [Remote deployment](docs/operations/remote-deployment.md) — installer roles, portal publication modes (Local/Direct/IIS), portal TLS renewal and remote client configuration.
- [`controld` on Linux](docs/operations/controld-on-linux.md) and [agent on Linux](docs/operations/agent-on-linux.md) — systemd install, HTTPS, firewalling and service hardening.

Local development quick start: follow [Local setup](docs/operations/local-setup.md) (`make web-install`, `make build`, `make test`, then run `controld`), or jump to [Build and development](#build-and-development) below.

## What's inside

### SQL Server audit collection

- The Rust agent reads SQL Server audit files and sys catalogs read-only, normalizes events into the shared `audit/v1` contract, keeps a cursor and buffers events on local disk when the control plane is unreachable.
- Agent traffic is always gRPC over mutual TLS. The control plane runs an internal certificate authority, registers one identity and client certificate per agent, renews certificates and checks revocation on every RPC and batch.
- Every heartbeat reports audit health (audit enabled/stopped, read errors, file coverage, reading-mode notices, free disk), so an instance that silently stops auditing shows up in the console.
- Inventory snapshots keep the SQL Server database/table/column catalog per instance, with sensitivity classifications when present, and support followed tables/procedures.

### Grouped audit log and noise exclusions

- The audit log groups a query or batch into one parent **query/batch** row with expandable child statements and counts, instead of showing dozens of separate action rows.
- Long statements split by SQL Server are collapsed into numbered parts with their offsets and warnings for missing or incomplete parts. The event detail shows the full SQL by default, can **copy SQL**, and keeps a **flat view** toggle for the per-event listing.
- The grouped API is `GET /api/events?grouped=1`; the plain `GET /api/events` listing stays available. Grouped reads scan a bounded recent window and show a non-blocking warning when the result was capped (`scan_capped`).
- Filters, search, pagination, per-instance and per-database views, event detail, timeline and incident drill-down all work over the same stored events.
- **Noise exclusions** are glob rules (`principal`, `database`, `action`, `object`, `client_host`, `host_name`, `application`) evaluated by the agent inside its SQL query. Excluded events stay in SQL Server's `.sqlaudit` files; a change or deletion stops hiding events on the next config refresh without re-running any SQL Server script.

### Alarms, incidents and notifications

- Alarm rules combine a filter, group-by, threshold, sliding window and notification action. Breaches open incidents per rule/group; incidents record acknowledgement and resolution, activity, team notes, related events, breakdown and CSV export.
- The **recommended alarm catalog** offers ready-made templates (failed-login patterns, privilege changes, outside-hours changes, baseline changes, classified-data access and more) that you preview and activate explicitly; nothing is activated automatically.
- **Maintenance windows** suppress alarm notifications while active without stopping incident creation or event coverage; audit-health notices are unaffected.
- Reusable notification channels support **email (SMTP), webhook, Slack and Teams**, with transient retry handling, delivery history and result categories. Alarm rules, audit-health notices and scheduled reports route through channels.

### Integrity, signed evidence and archive

- **Reconciliation** compares events delivered per audit file with events stored since the agent started, surfacing buffer/duplicate/retry issues.
- **Integrity seals** cover closed UTC hours with a SHA-256 hash chain per instance. Verification detects changed, added or removed events and a broken chain. Seals can be exported as JSON for off-site anchoring; the console shows missing-hours and coverage health.
- **Signed evidence packages** export an incident or a filtered event range as a ZIP with `events.jsonl`, `manifest.json` and an Ed25519 signature over the manifest. The public key is exportable from Settings, and `controld` verifies a package offline without the database or data directory:

  ```sh
  controld verify-evidence evidence.zip --public-key archive-public.pem
  ```

- The **cold archive** writes older days to gzip JSONL files with signed manifests, verified offline with `controld verify-archive`. Archived events can be consulted from the API with the same filters and grouped contract.

### Reports, timeline and dashboard

- **Dashboard**: attention band (`Requiere atención`), event/failure/DDL/permission totals with previous-window comparison, activity chart, breakdowns by database/object/application, failed logins, recent changes, alarm counts, fleet/agent status and fleet health.
- **Management reports**: per-principal, per-instance, prepared risk and trend reports compared with the previous period; saved decisions (`revisado`, `justificado`, `requiere_accion`); CSV and PDF export; daily/weekly **scheduled reports** that notify channels and keep the latest run files.
- **Timeline**: chronological view of one principal and/or client IP across instances and instances/databases, grouped by platform-zone day.

### Real-time updates

- The control plane exposes `GET /api/stream` (Server-Sent Events) over the same HTTP listener, bearer authentication and route policy (any admin or viewer). Web and desktop consoles show live/reconnecting status and dismissible toasts, and refresh affected views on `audit.events`, incidents, agent status, backups, reports, archive, integrity, settings and security events. Reconnect resumes from the last event id with a full refresh on resync, and fallback polling runs every 60 s while live (every 15 s when disconnected). New ingest events also wake the alarm evaluator for earlier alarm evaluation. See [Reactive real-time updates](docs/features/realtime/README.md).

### Backups and retention

- Retention deletes events older than the configured window (default 90 days; `0` keeps events indefinitely) and keeps the SQLite database in WAL mode.
- **Encrypted backups** produce a `.sqlbackup` archive containing the consistent database snapshot, internal CA and master key, encrypted with argon2id + AES-256-GCM in streaming 1 MiB authenticated chunks (format version 2, no artificial size cap beyond disk/filesystem).
- Backups can be downloaded on demand (`POST /api/backup`) or configured as **scheduled daily/weekly backups** into a destination directory with count-based retention (`retention_count`, 1–50, default 7). The passphrase is never stored.
- Restore with `controld restore-backup`, which accepts v1/v2 `.sqlbackup` and legacy `.zip` backups and verifies/handles them before touching the data directory.

### Access control and security

- Two roles (`admin`, `viewer`) with a per-route policy table.
- **AD/LDAP directory login** with role mapping, optional **TOTP MFA** (authenticator `otpauth://` enrollment, single-use recovery codes, admin reset with `controld mfa-reset`) and login throttling. No external SSO/IdP service is required.
- A permanent **break-glass admin token**, **scoped API tokens** (`read`/`admin`, optional expiry, rotation and revocation), and directory **sessions** that admins can list and revoke. The desktop console reads local `admin.token` files only when the resolved API base is loopback; remote hosts require an explicit token (`--token`, `SQLAUDIT_TOKEN`, `--token-file` or `SQLAUDIT_TOKEN_FILE`) or directory login.
- An **admin action audit trail** records admin-role mutations (actor, method, path and final status; no query strings, bodies or secrets).
- Secrets stored by the control plane — SQL passwords, CA key, SMTP/LDAP passwords, TOTP secrets, channel URLs and the archive signing key — are sealed with AES-256-GCM under the master key. On Windows the master key can be protected with DPAPI; elsewhere it is a `0600` file (or supplied through `CONTROLD_MASTER_KEY`).
- Security notes for evaluators: the SQLite database file is not encrypted as a whole (protect the data directory with OS permissions and use host disk encryption), MFA is optional and applies to directory logins only, and the break-glass admin token and API tokens cannot use MFA by design. See [Data classification](docs/security/data-classification.md) and the [Threat model](docs/security/threat-model.md).
- Outbound target policy: administrator-configured **LDAP/AD directories and SMTP relays** may use loopback or private networks (RFC1918/IPv6 ULA), while link-local (including cloud metadata), multicast and unspecified addresses stay blocked; **webhooks, Slack, Teams and notification channels** keep the strict policy that also refuses loopback and private addresses, re-checked at save, DNS dial and every redirect.
- No product telemetry. The control plane checks GitHub Releases at startup and hourly for the signed update descriptor (`latest.json`) and downloads the installer from GitHub only when an admin applies an update; other outbound connections go only to the SMTP, LDAP and notification/webhook endpoints you configure. Agents connect to SQL Server and to the control plane.

### Deployment, installer roles and portal TLS

- **Installer roles**: one Windows installer serves **Full** (service, agent factory, desktop console, TUI, shortcuts and local client configuration), **Server** (service and agent factory only; the admin token stays in the data directory) and **Client** (desktop console and TUI only for operator workstations, configured with `SERVER_URL` and optional `CA_CERT`, with no service, data directory or local admin token), selected in the wizard or with `/role=full|server|client`. The role is recorded and preserved on upgrade; changing role requires uninstalling first.
- **Portal publication modes**: Full and Server choose **Local** (loopback HTTP only), **Direct** (`controld` terminates HTTPS with a PEM certificate chain and key; 443 default) or **IIS** (IIS terminates HTTPS and reverse-proxies to loopback `controld`). IIS mode requires IIS, URL Rewrite and ARR plus a valid certificate with private key in `LocalMachine\My` or an existing HTTPS binding; preflight runs before any changes, the certificate stays managed by IIS/Windows, and the installer creates the dedicated site, app pool, HTTPS/SNI binding, rewrite rule, ARR settings and firewall rule; on failure or uninstall it reverts or removes only those installer-owned IIS objects. Direct mode stores the certificate and key as managed data-directory files (`portal-tls.crt`/`portal-tls.key`).
- **Installer wizard helpers**: time zone dropdown (419 IANA zones plus keep current), **Browse…** file pickers for certificate, key and CA fields (typed paths still accepted), per-field **i** info tooltips, optional best-effort platform time zone applied after start, and Windows Firewall opening for the portal port when elevated (best effort).
- **Portal TLS renewal**: in Direct mode `controld` hot-reloads the configured certificate/key pair (15 s poll plus throttled handshake check) without restarting, so external ACME tools can write the managed files. Admins can inspect and replace the served pair in the web console **Settings › General › Certificado TLS** or desktop **Settings › Servidor › Certificado del portal**, or through `GET`/`PUT /api/settings/tls` (admin only, 256 KiB JSON limit); replacement is validated (certificate, key, match, validity, host) and atomic with rollback. In IIS mode `/api/settings/tls` reports `managed:false`; renew in IIS/Windows. See [Remote deployment](docs/operations/remote-deployment.md#renew-the-portal-tls-certificate-direct-mode).

### Platforms and consoles

- **Web console**: Svelte 5 + Vite SPA embedded in the `controld` binary; no external CDN or font dependencies and works offline.
- **Native desktop console**: Rust + GPUI (`sql-audit-desktop`) over the same HTTP API, installed by the Windows installer.
- **Terminal UIs**: `sqlaudit-tui` is a keyboard-only, read-only triage panel for SSH/Windows Server Core (Panel, Audit log, Alarms, Agents); `sqlaudit-agent console` manages the agent on Linux and Windows.
- **Servers**: Windows installer and Linux systemd deployments for the control plane; agents on Windows and Linux (including SQL Server on Linux). The Windows installer also provisions agents.

## Architecture

<p align="center">
  <img src="docs/images/c4-containers.svg" alt="C4 container diagram: SQL Server audit files, Rust agent, Go controld control plane with embedded SQLite, web SPA and desktop console" width="860">
</p>

`controld` is a single Go daemon with embedded SQLite (`modernc.org/sqlite`, pure Go, cgo-free), gRPC ingest, HTTP API, embedded web UI, alarm engine, agent factory and internal CA. The agent is the only component that talks to SQL Server. Front ends (web, desktop, TUI) use the same HTTP API.

- [Architecture notes](docs/architecture.md) — original architecture notes, authentication, backup, certificates and control-plane behavior.
- [C4 containers](docs/architecture/c4-containers.md) — current container view and responsibilities.
- [C4 system context](docs/architecture/c4-context.md) and [Deployment](docs/architecture/deployment.md) — people, external systems, hosts, ports and default paths.
- [Documentation map](docs/README.md) — entry point to architecture, ADRs, security, operations, API and feature docs.

## Security and authentication

Report vulnerabilities privately following [SECURITY.md](SECURITY.md); do not open public issues for them.

- [Authentication and authorization](docs/security/auth.md) — agent mTLS identity, admin token, scoped API tokens, directory sessions, TOTP MFA, roles and route policies.
- [Access control](docs/features/access-control/README.md) — how directory login, MFA, tokens, sessions and the admin audit trail work.
- [Data classification](docs/security/data-classification.md) — what the platform stores, where statement text travels and how secrets are protected.
- [Threat model](docs/security/threat-model.md) — trust boundaries, STRIDE analysis, controls present and residual gaps.
- [Signed evidence packages](docs/operations/evidence-package.md) and [Audit integrity](docs/operations/audit-integrity.md) — seals, reconciliation, export and offline verification.
- [Back up and restore](docs/operations/runbooks/backup-and-restore.md) — encrypted backups, passphrase handling and restore.

## Documentation

The technical documentation lives in [docs/README.md](docs/README.md) (English).

| Area | Start here |
|---|---|
| Run it locally | [Local setup](docs/operations/local-setup.md) |
| Deploy, upgrade, roll back | [Deploy and rollback](docs/operations/deploy-and-rollback.md), [Remote deployment](docs/operations/remote-deployment.md) |
| Linux control plane / agents | [`controld` on Linux](docs/operations/controld-on-linux.md), [agent on Linux](docs/operations/agent-on-linux.md), [SQL Server on Linux](docs/operations/sql-server-on-linux.md) |
| HTTP and gRPC API | [HTTP API](docs/api/http.md), [gRPC audit API](docs/api/grpc-audit.md) |
| Features | [Audit ingestion](docs/features/audit-ingestion/README.md), [Audit log](docs/features/audit-log/README.md), [Noise exclusions](docs/features/noise-exclusions/README.md), [Alarms](docs/features/alarms/README.md), [Alert catalog](docs/features/alert-catalog/README.md), [Notification channels](docs/features/notification-channels/README.md), [Agent audit health](docs/features/agents/README.md), [Reports](docs/features/reports/README.md), [Dashboard and attention](docs/features/dashboard-attention/README.md), [Real-time updates](docs/features/realtime/README.md), [Instances and certificates](docs/features/instances-and-certificates/README.md), [Access control](docs/features/access-control/README.md), [Inventory tracking](docs/features/inventory-tracking/README.md), [Storage and retention](docs/features/storage-and-retention/README.md) |
| Operations | [Configuration](docs/operations/config.md), [Errors](docs/operations/errors.md), [TUI panel](docs/operations/tui-panel.md), [Agent console](docs/operations/agent-console.md), [Release procedure](docs/operations/release.md), [Archive runbook](docs/operations/runbooks/archive.md), [Revoke an agent](docs/operations/runbooks/revoke-an-agent.md), [Reinstall or upgrade an agent](docs/operations/runbooks/reinstall-an-agent.md) |

## Build and development

### Layout

```
agent/            Rust Cargo workspace (agent-core lib, agent-bin binary)
control-plane/    Go module github.com/sqlaudit/control-plane
  cmd/controld/   daemon entrypoint
  internal/       ingest, store, rules, factory, api
proto/            buf module; gRPC/event contract (audit/v1)
web/              Svelte 5 + Vite web UI source
  src/            views, components and shared constants
desktop/          native GPUI desktop console (Rust crate sql-audit-desktop)
docs/             architecture and engineering standards
odd/              task and specification documents
Makefile
```

### Brand

Application logo sources and generated icons (SVG, PNGs, ICO) live in `brand/`; regenerate them with `node brand/build-assets.mjs`.

### Prerequisites

The Makefile calls these tools directly: Go (version pinned in `control-plane/go.mod`), Rust with Cargo, Node.js with npm, and `buf` for `make lint` / `make fmt`. See [CONTRIBUTING.md](CONTRIBUTING.md) and [Local setup](docs/operations/local-setup.md).

### Make targets

| Target | Action |
|---|---|
| `make web-install` | install web UI dependencies (`cd web && npm install`) |
| `make web-build` | build the web UI into `control-plane/internal/api/static` |
| `make build` | `web-build` + `go build` + `cargo build` |
| `make lint` | `buf lint`, `go vet`, `cargo clippy` |
| `make fmt` | `gofmt`, `cargo fmt`, `buf format` |
| `make test` | `go test` + `cargo test` |
| `make desktop-build` | build the desktop console (`cd desktop && cargo build`) |
| `make desktop-run` | run the desktop console |
| `make host-installer` | build the Windows host installer into `dist/` |
| `make release` | host installer + `latest.json` (requires `VERSION=X.Y.Z`) |

### Web UI

The web UI is a Svelte 5 + Vite single-page app in `web/`. Its production bundle is generated into `control-plane/internal/api/static/` and embedded into the Go binary with `go:embed`, so `go build ./...` works without Node or npm installed. Built assets are kept in the repository; run the web build after changing anything under `web/`.

```sh
cd web
npm install
npm run dev    # dev server, proxies /api to http://127.0.0.1:8080
npm run build  # writes index.html + assets/ into control-plane/internal/api/static/
```

Or use `make web-install` and `make web-build`. The UI has no external CDN or font dependencies and works offline.

### Desktop app

The native GPUI console lives in `desktop/` (binary `sql-audit-desktop`). It reads the control-plane API over loopback (default `http://127.0.0.1:8080`; override with `--api <url>` or `SQLAUDIT_API`).

```sh
cd desktop
cargo build
cargo run                              # against http://127.0.0.1:8080
cargo run -- --api http://127.0.0.1:9000
```

Or use `make desktop-build` / `make desktop-run`. Keys: `1`-`9` switch to the first nine views in sidebar order (Panel, Audit log, Instances, Databases, Agents, Agent logs, Alarms, Noise / Exclusions and Settings); Reports, Timeline and Integrity have no number key and open from the sidebar. `j`/`k` or arrows move the selection, `Enter` toggles event details or drills into the audit log from Instances/Databases, `Esc` clears filters, `r` refreshes, `q` quits.

### Terminal UIs

`sqlaudit-tui` is the keyboard-only terminal panel for the console API; on Windows it is installed by the host installer and can also be built from source (`cd desktop && cargo build --release --bin sqlaudit-tui`). Its keys, connection flags and profile file are documented in [docs/operations/tui-panel.md](docs/operations/tui-panel.md). `sqlaudit-agent console` is the full-screen agent management console on Linux and Windows; see [docs/operations/agent-console.md](docs/operations/agent-console.md).

### Build the host installer

The host installer is a single `sqlaudit-platform-setup-<version>.exe`: the platform setup stub with a deterministic ZIP payload appended, followed by a 16-byte trailer (payload length as u64 little-endian + `SQLAUPT1`). The same executable serves the Full, Server and Client roles and the Local/Direct/IIS portal modes described in [Remote deployment](docs/operations/remote-deployment.md); wizard and `/quiet` options are listed in [Deploy and rollback](docs/operations/deploy-and-rollback.md). The version comes from `VERSION` in the `Makefile` (`VERSION ?= 0.1.77`).

```sh
make host-installer
```

This builds `controld.exe`, the desktop console, the TUI panel, the platform setup stub, the agent setup stub and the agent release binary, then runs `packhost` to write:

- `dist/sqlaudit-platform-setup-<version>.exe` — the installer
- `dist/sqlaudit-platform-setup-<version>.exe.sha256` — `sha256sum`-compatible checksum
- `dist/sqlaudit-platform-setup-<version>.manifest.json` — name, version, payload entry hashes and installer SHA-256

The payload ZIP contains `controld.exe`, `sql-audit-desktop.exe`, `sqlaudit-tui.exe`, `agent-bin/agent-bin.exe` and `agent-bin/sqlaudit-agent-setup.exe`; each role installs its subset (Full all host components, Server service and agent factory, Client desktop and TUI only). `sqlaudit-tui.exe` is the keyboard-only terminal triage panel for the console API ([docs/operations/tui-panel.md](docs/operations/tui-panel.md)). It is installed in the install directory next to `sql-audit-desktop.exe`, so a running `sqlaudit-tui.exe` can block uninstall of that directory: close it first. `packhost` can also be run directly from `control-plane/`:

```sh
cd control-plane
go run ./cmd/packhost -setup <stub.exe> -out <out.exe> [-version <v>] \
  [-controld <exe>] [-desktop <exe>] [-tui <exe>] [-agent <exe>] [-agent-setup <exe>] \
  [-manifest <file>]
```

To verify a built installer without installing anything, extract its payload (the `SQLAUDIT_SETUP_NO_ELEVATE` variable also skips the elevation relaunch):

```sh
SQLAUDIT_SETUP_NO_ELEVATE=1 ./dist/sqlaudit-platform-setup-0.1.77.exe /extract=<dir>
```

See [docs/engineering-standards.md](docs/engineering-standards.md) and [docs/architecture.md](docs/architecture.md), and the [release procedure](docs/operations/release.md) for tags, artifacts and signing.

### Checks

Three GitHub Actions workflows cover the repository; the details are in [docs/operations/release.md](docs/operations/release.md#continuous-integration).

- `ci-linux` runs on every push to `main` and every pull request, and cancels the run it supersedes on the same workflow and branch.
- `agent-service` and the release dry run (`Release`) are opt-in on pull requests: a pull request push runs only `ci-linux`; to run the other two, add the label `ci-completo` to the pull request (any label other than it is ignored) or run them by hand on the branch (`gh workflow run agent-service.yml --ref <branch>`, `gh workflow run release.yml --ref <branch> -f dry_run=true`). Label runs are for the commit the label was added on: after a new push, remove and add the label again or run by hand.

Do not push a `v*` tag until the checks are green on the commit being released.

## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for build, test, lint and commit conventions, and follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Security

Report security issues privately rather than in public issues; see [SECURITY.md](SECURITY.md) for supported versions and how to report a vulnerability.

## License

SQL Audit Platform is licensed under the [MIT License](LICENSE).
