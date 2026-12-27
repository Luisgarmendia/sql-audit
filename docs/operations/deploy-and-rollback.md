---
title: Deploy and rollback
owner: TBD
sources:
  - Makefile
  - README.md
  - control-plane/cmd/controld/main.go
  - control-plane/cmd/controld/restore.go
  - control-plane/cmd/controld/mfa_reset.go
  - control-plane/cmd/packhost/main.go
  - control-plane/internal/api/storage.go
  - control-plane/internal/api/backup_schedule.go
  - control-plane/internal/store/store.go
  - control-plane/internal/svc/commands.go
  - control-plane/internal/svc/plan.go
  - control-plane/internal/svc/platform_unix.go
  - control-plane/internal/svc/platform_windows.go
  - desktop/src/bin/platform_setup/args.rs
  - desktop/src/bin/platform_setup/core.rs
  - desktop/src/bin/platform_setup/plan.rs
  - desktop/src/bin/setup/args.rs
  - desktop/src/bin/setup/core.rs
  - desktop/src/bin/setup/quiet.rs
  - agent/crates/agent-bin/src/install.rs
  - agent/crates/agent-bin/src/plan.rs
  - agent/crates/agent-bin/src/platform_windows.rs
  - agent/crates/agent-bin/src/platform_unix.rs
  - control-plane/internal/factory/install_templates.go
verified: f37c951
status: current
---

# Deploy and rollback

Where each component runs, its ports, service names and data directory are documented in
[deployment.md](../architecture/deployment.md). This document is the procedure: build the
installer, install or upgrade the host, provision agents, and roll back a binary or the
data. Configuration flags are listed in [config.md](config.md).

```mermaid
stateDiagram-v2
    [*] --> NotInstalled
    NotInstalled --> Stopped: controld install-service
    Stopped --> Running: service start
    Running --> Stopped: service stop
    Stopped --> NotInstalled: controld uninstall-service
    Running --> NotInstalled: controld uninstall-service (stops it first)
```

## Build the host installer

```sh
make host-installer
```

`VERSION` defaults to `0.1.77` (`Makefile` `VERSION ?= 0.1.77`) and is stamped into the Go binary
(`GO_VERSION_LDFLAGS`) and into every output name. The target builds `controld.exe`, the
desktop console, the TUI panel, the platform and agent setup stubs and the release agent
binary, then runs `packhost` (`Makefile`). Outputs in `dist/` (`README.md`;
`control-plane/cmd/packhost/main.go`):

- `sqlaudit-platform-setup-<version>.exe` — the installer
- `sqlaudit-platform-setup-<version>.exe.sha256` — `sha256sum`-compatible checksum
- `sqlaudit-platform-setup-<version>.manifest.json` — name, version, payload entry hashes and
  installer SHA-256

The payload contains `controld.exe`, `sql-audit-desktop.exe`, `sqlaudit-tui.exe`,
`agent-bin/agent-bin.exe` and `agent-bin/sqlaudit-agent-setup.exe` (`README.md`;
`control-plane/internal/packhost`). `sqlaudit-tui.exe` is the terminal triage panel for the
console API ([tui-panel.md](tui-panel.md)).
`packhost` can also be run directly (`README.md`):

```sh
cd control-plane
go run ./cmd/packhost -setup <stub.exe> -out <out.exe> [-version <v>] \
  [-controld <exe>] [-desktop <exe>] [-tui <exe>] [-agent <exe>] [-agent-setup <exe>] \
  [-manifest <file>]
```

Its flags default to `control-plane/dist/controld.exe`,
`desktop/target/release/sql-audit-desktop.exe`, `desktop/target/release/sqlaudit-tui.exe`,
`agent/target/release/agent-bin.exe` and
`desktop/target/release/sqlaudit-agent-setup.exe` (`control-plane/cmd/packhost/main.go:run`).

Verify a built installer without installing anything (`README.md`):

```sh
SQLAUDIT_SETUP_NO_ELEVATE=1 ./dist/sqlaudit-platform-setup-<version>.exe /extract=<dir>
```

## Install or upgrade the host

Double-click the installer for the wizard and choose a role (`Completo`, `Servidor` or
`Cliente`), or run it unattended:

```text
sqlaudit-platform-setup-<version>.exe /quiet [/role=full|server|client] [/installdir=<dir>] [/datadir=<dir>] [KEY=VALUE ...]
```

Options are parsed by `desktop/src/bin/platform_setup/args.rs` (`/x`, `--x` and `-x` are
equivalent spellings):

| Option | Meaning |
|---|---|
| `/quiet` (`/q`, `/silent`) | unattended; never opens a window |
| `/role=full\|server\|client` (`/server`, `/client`, `ROLE=...`) | installed role: `full` (default), `server` or `client` |
| `/installdir=<dir>` | install directory (default `C:\Program Files\SQL Audit Platform\platform`) |
| `/datadir=<dir>` | data directory (default `C:\ProgramData\SQL Audit Platform\platform`) |
| `/extract=<dir>` | extract the payload and exit |
| `/uninstall` | uninstall using the recorded role |
| `/keepdata` | with `/uninstall`: keep the data directory |
| `/lang=<es\|en>` (`--lang`, `-lang`) | installer language: `es` (default) or `en`; `SQLAUDIT_LANG` applies when the flag is absent, and invalid values fall back to `es` |
| `KEY=VALUE` | overrides: `HTTP_ADDR`, `GRPC_ADDR`, `INSTALL_DIR`, `DATA_DIR`, `ADVERTISE_ADDR`, `LAUNCH` (`0` or `1`), `SERVER_URL`, `CA_CERT`, `PUBLIC_URL`, `PORTAL_MODE` (`local\|direct\|iis` plus aliases), `IIS_SITE_NAME`, `IIS_CERT_THUMBPRINT`, `HTTP_HOSTS` (alias `HTTP_TLS_HOSTS`), `HTTP_TLS_CERT`, `HTTP_TLS_KEY`, `CLIENT_CA_CERT`, `PLATFORM_TIMEZONE` |

Defaults come from `desktop/src/bin/platform_setup/plan.rs:InstallConfig::default`
(`HTTP_ADDR=127.0.0.1:8080`, `GRPC_ADDR=0.0.0.0:9443`); `/installdir` and `/datadir` win over
the `INSTALL_DIR`/`DATA_DIR` overrides (`InstallConfig::from_args`).

In the wizard, entering an `https://` `PUBLIC_URL` or a TLS certificate/key switches an
untouched default `127.0.0.1:8080` bind to the HTTPS default `0.0.0.0:443`; the auto-switch
is one-way and never overwrites a custom bind. The `/quiet` defaults stay
`127.0.0.1:8080`.

In the wizard, the platform time zone is chosen from a dropdown, the file fields
(`CA_CERT`, `HTTP_TLS_CERT`, `HTTP_TLS_KEY`, `CLIENT_CA_CERT`) have an **Examinar…** /
**Browse…** button while still accepting a typed or pasted path, and every editable
text/file field and the time zone show an **i** icon with a description of the field
(Spanish and English).

### Roles

One installer package serves three roles (`plan.rs:InstallRole`), recorded in
`install-role.txt` inside the install directory (`core.rs:write_recorded_role`):

| Role | Installed components | Config and user-profile effects |
|---|---|---|
| `full` (default) | `controld` service, agent factory, desktop console, TUI, shortcuts, TUI `PATH` entry | Copies `admin.token` to `%APPDATA%\SQL Audit Platform`, writes `api-base.txt` and `server.conf` with the portal URL and optional `CLIENT_CA_CERT`, installs shortcuts |
| `server` | `controld` service and agent factory in `<data-dir>\agent-bin` | No desktop/TUI copies, shortcuts or `PATH` entry; no `%APPDATA%` token, `api-base.txt` or `server.conf`; the admin token stays in `<data-dir>\admin.token` |
| `client` | Desktop console, TUI, shortcuts, TUI `PATH` entry | No service, data directory or `admin.token` requirement; requires `SERVER_URL` (https remote, http loopback) and optional `CA_CERT`; writes `server.conf` (`url=` and `ca_cert=server-ca.pem` when present) and `api-base.txt` |

A legacy installation without `install-role.txt` counts as `full`. Upgrades without an
explicit role preserve the recorded role; an explicit different role on an existing
installation is rejected with `Cannot change this installation from <current> to
<requested>; uninstall first or keep the same role` (`plan.rs:resolve_install_role`).

### Portal fields (Full and Server)

Full and Server choose a portal publication mode (`plan.rs:PortalMode`): `local` (default,
loopback HTTP), `direct` (`controld` terminates HTTPS with a PEM certificate/key) or `iis`
(IIS publishes HTTPS with its own certificate and reverse-proxies to loopback `controld`).
The Client role ignores the publication mode. The IIS prerequisites, preflight and manual
verification are in [Publish the portal through IIS](remote-deployment.md#publish-the-portal-through-iis-proxy-mode)
in [Remote deployment](remote-deployment.md).

- `PORTAL_MODE`: `local`, `direct` or `iis` (case-insensitive; aliases `solo-local`,
  `solo local`, `solo_local`, `local-only`; `directo`, `direct-tls`, `direct_tls`;
  `iis-proxy`, `iis_proxy`, `iis-proxy-https`). When unset it is derived: `direct` when
  `HTTP_TLS_CERT`/`HTTP_TLS_KEY` are set or `PUBLIC_URL` starts with `https://`, otherwise
  `local`. An unknown value is rejected before install. Explicit `local` rejects TLS
  paths; `direct` requires the TLS pair; `iis` rejects `HTTP_TLS_CERT`/`HTTP_TLS_KEY`.
- `PUBLIC_URL`: public console URL, for example `https://host` (port 443 implicit; a custom
  port is written explicitly). Required and `https://` when `HTTP_ADDR` is non-loopback
  (Local/Direct) and required with `https://` in IIS mode. Used for the printed console URL
  and the local client configuration (`server.conf`, `api-base.txt`). It is not passed to
  `controld`; incident links use the daemon's `--public-url` separately.
- `HTTP_ADDR`: portal bind address, passed to `install-service --http-addr`. A non-loopback
  bind requires TLS and an `https://` `PUBLIC_URL`. In IIS mode it must be loopback with an
  explicit port (`127.0.0.1:8080` default) and becomes the backend URL in the IIS rewrite
  rule. In the wizard an `https://` `PUBLIC_URL` or a TLS certificate/key switches an
  untouched default `127.0.0.1:8080` to `0.0.0.0:443`; custom binds are never overwritten
  (selecting IIS restores loopback `127.0.0.1:8080` when the bind was still a default).
- `IIS_SITE_NAME`: default `SQL Audit Platform`; site name created/updated in IIS mode, with
  app pool `<IIS_SITE_NAME> Pool`. An existing site/pool not owned by this installer is
  refused.
- `IIS_CERT_THUMBPRINT`: optional SHA-1 (40 hex) or SHA-256 (64 hex) thumbprint of a
  certificate in `LocalMachine\My` with private key; spaces and `:` accepted. In IIS mode,
  when empty the certificate of an existing IIS HTTPS binding for the public host/port is
  reused. The certificate is never imported, copied or exported.
- `HTTP_HOSTS` (alias `HTTP_TLS_HOSTS`): comma-separated allowed `Host` names/IPs passed as
  `--http-hosts`; the non-loopback `PUBLIC_URL` host (including the IIS public host) is added
  automatically.
- `HTTP_TLS_CERT` / `HTTP_TLS_KEY`: Direct mode only; required together and rejected in IIS
  mode. The certificate may be a PEM chain or a DER certificate converted to PEM; the key
  must be PEM. The installer stages them at the managed paths `<data-dir>\portal-tls.crt`
  and `<data-dir>\portal-tls.key`, gives the key a restricted ACL (current user,
  Administrators, SYSTEM), rolls back on a copy or ACL failure, and passes those managed
  paths to `install-service` (`--http-tls-cert`, `--http-tls-key`). Repeated
  installs/upgrades are safe. PKCS#12/PFX bundles are rejected with guidance to export PEM.
  In the wizard both fields offer an **Examinar…** / **Browse…** button (native Windows file
  picker filtered to PEM/CRT/CER/KEY); cancelling keeps the current path and non-Windows
  reports that the picker is unavailable. Typed or pasted paths remain accepted. Replacing
  the managed files or updating from the consoles/API renews the served certificate through
  hot reload without reinstalling; existing direct installs configured with other
  `--http-tls-cert`/`--http-tls-key` paths also hot-reload those files.
- `CLIENT_CA_CERT`: readable CA bundle. `full` copies it to `%APPDATA%\SQL Audit Platform\server-ca.pem`
  and writes `ca_cert=server-ca.pem` in `server.conf` (also accepted in IIS mode with
  `/quiet` for a corporate CA on the local desktop; the IIS wizard hides the Direct TLS
  block); `server` only validates the path and does not configure `controld` trust or copy
  it.
- `PLATFORM_TIMEZONE`: optional IANA time zone applied best-effort after the service starts
  via `PUT /api/settings/timezone` using `<data-dir>\admin.token`; failures are warnings and
  blank leaves the stored default. In the wizard it is selected from a dropdown of 419 IANA
  zones plus **Mantener la actual** / **Keep current** (no free-text editing). In `/quiet`
  `PLATFORM_TIMEZONE` is unchanged and validated with the existing IANA name check.

When elevated, the installer opens the Windows Firewall TCP port when applicable: the port
of a non-loopback `HTTP_ADDR` in Direct mode (443 with the default HTTPS bind), or the public
HTTPS port in IIS mode (443 by default or the explicit `PUBLIC_URL` port) with `netsh` (best
effort; a failure is logged). `install-service` opens the gRPC firewall rule. The end-to-end
remote procedure is in [Remote deployment](remote-deployment.md).

What an install does (`desktop/src/bin/platform_setup/core.rs:install`):

1. Resolves and validates the role and config, checks the payload for the role
   (`full`: `controld` + desktop + TUI; `server`: `controld`; `client`: desktop + TUI) and,
   in IIS mode, runs the full IIS preflight before stopping services, copying files or
   changing configuration (`iis.rs:preflight_for_install`). Any preflight failure aborts with
   no changes.
2. For `full` and `server`, stops an existing `SqlAuditPlatformControl` service only when its
   binary is under the install directory (or the legacy one); a service owned by another
   product fails the install (`plan.rs:service_decision`,
   `plan.rs:bin_path_under_install_dir`).
3. Copies the role's payload files into the install directory and the agent-factory binaries
   into `<data-dir>\agent-bin` (not for `client`).
4. For `full` and `server`, when direct HTTPS is configured, validates the TLS pair and
   stages it at the managed paths `<data-dir>\portal-tls.crt` and
   `<data-dir>\portal-tls.key` (derived from a DER certificate as PEM; key ACL restricted to
   the current user, Administrators and SYSTEM; a copy or ACL failure restores the previous
   files and aborts the install). It then runs `controld.exe install-service --install-dir ...
   --data-dir ... --http-addr ... --grpc-addr ... --agent-binary-dir ... [--advertise-addr ...]
   [--http-tls-cert ... --http-tls-key ...] [--http-hosts ...]` (`plan.rs:install_service_args`)
   with the managed TLS paths in Direct mode only; in IIS mode no TLS flags are passed and
   `--http-hosts` includes the public IIS host. It then provisions IIS in IIS mode (site,
   pool, HTTPS/SSL binding, `web.config`, ARR settings, auth, ACL; rollback on failure), adds
   the portal firewall rule when applicable and applies `PLATFORM_TIMEZONE`.
5. Writes the role's client/provisioning files: `full` copies the admin token to
   `%APPDATA%\SQL Audit Platform\admin.token`, writes `api-base.txt` and `server.conf` from
   the portal URL (plus the `CLIENT_CA_CERT` copy), and creates shortcuts and the TUI command;
   `server` leaves the token in the data directory and does not touch `%APPDATA%`; `client`
   writes `api-base.txt` and `server.conf` from `SERVER_URL` (plus the `CA_CERT` copy) and
   creates shortcuts and the TUI command.
6. Copies the setup executable into the install directory for uninstall, registers
   `HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\SqlAuditPlatform`
   (`plan.rs:REG_SUBKEY`), writes `install-role.txt` and, for `full`/`server`, writes
   `<INSTALL_DIR>\install-state.txt` with the portal mode and IIS ownership/prior ARR state
   (`iis.rs:write_install_state`).

The run log is `%TEMP%\sqlaudit-platform-setup.log`; for `full` and `server` it is also
copied to `<DATA_DIR>\logs\platform-setup.log` (`desktop/src/bin/platform_setup/quiet.rs`,
`core.rs:persist_platform_log`).

**Upgrade** means running the new installer over the installation: it preserves the recorded
role when no role is passed, detects the existing owned service for `full`/`server`, stops it,
replaces the binaries and recreates and starts the service, leaving the data directory in
place (`core.rs:prepare_existing_install`, `core.rs:install`). For `full` and `client` it also
rewrites `%APPDATA%\SQL Audit Platform\api-base.txt` (and `server.conf`) with the effective
URL, so a changed custom port, `PUBLIC_URL` or `SERVER_URL` reaches the desktop console and
TUI. In IIS mode an upgrade reads `<INSTALL_DIR>\install-state.txt`, re-runs the IIS preflight
and updates the owned site/pool/binding idempotently, preserving the certificate binding and
ARR settings; reinstalling an IIS installation in Local or Direct mode does not remove the
old IIS site/pool/binding (uninstall first or clean up manually). The embedded SQLite schema
is migrated when `controld` next opens the database
(`control-plane/internal/store/store.go:Open` runs `migrate`).

### First start after an upgrade: index build

Migrations run before `controld` listens. Migration
`0027_report_principal_index.sql` builds an index over every stored event, so on a
large database the first start blocks for as long as that takes: the Windows service
already shows as running, but the web console, API and agent ingest do not answer
yet. Agents buffer events on disk meanwhile, up to their buffer limit (64 MiB by
default). Do not kill the process to
hurry it; an interrupted migration is rolled back and starts again on the next start.

On a development PC, 627k events (624 MiB) took about 2-3 s and grew the file by
28 MiB. This depends on disk, CPU and data; expect longer on a larger database or a
slower disk, and check for free disk space (the index and the write-ahead log need it).
Additive migration `0044_alarm_incident_spelling_index.sql` also builds the expression
index `idx_alarm_incidents_rule_lower_group` on `alarm_incidents` (for the case-folded
past-incident lookup) during the same first start; it only covers incident rows, not
audit events, so it is small next to `0027`.

`install-service` (and therefore the platform setup and the in-app update on Windows)
waits for this first start (`control-plane/internal/svc/wait.go`). A normal start returns
as soon as `GET /api/session` answers `401`. While the service manager reports the service
as running, the wait continues for up to 30 minutes and prints a progress line about every
30 seconds; if the service stops or fails to start, it fails at once. If the service state
cannot be read, the wait is 20 seconds.

If the 30 minutes expire with the service still running, the command fails while the
service keeps preparing the database, and the platform setup has not copied the admin
token, created the shortcut or registered the Add/Remove Programs entry. Do not stop the
service. Wait until `controld status` reports HTTP up, then run the setup again. On Linux
follow `journalctl -u sql-audit-platform`; the Windows service writes no log file.

The binary replacement is all or nothing (`desktop/src/bin/platform_setup/upgrade.rs`):

1. After terminating a running `sql-audit-desktop.exe` the installer waits for it to exit
   (at most 30 s) before copying. A host update requested from the desktop console on
   Windows starts a hidden sibling `sqlaudit-tui.exe` helper beforehand that reopens the
   console in the user session once the installer finishes; an update started from the web
   console or CLI does not reopen it ([apply a host update](release.md#apply-a-host-update)).
2. Every payload file (`controld.exe`, `sql-audit-desktop.exe`, `sqlaudit-tui.exe`, the
   `agent-bin` factory binaries) is first copied to `<name>.new` next to its destination and
   its SHA-256 is checked against the payload; a mismatch replaces nothing.
3. A copy or replacement that fails with a sharing violation or access denied (os error 32 or 5) is retried with
   backoff for at most 30 s. A destination that is still locked is renamed aside to
   `<name>.old` and the new file is put in place. `*.old` leftovers are removed at the next
   install.
4. If a replacement fails, the files already replaced are restored from their backups, the
   previous service is started again and the install ends with `result: failed`. If the
   final placement fails after a destination was renamed aside, the original is put back
   under its own name, and no `.new`, `.old` or `.bak` file remains. A file that cannot be
   restored is named in the result line with the reason and which version is at the destination
   (as a last resort the new binary is put back so the destination is never missing); its `.bak`
   keeps the original and the line says it is the only remaining copy; the
   preceding `[FAIL] cannot replace <file>: <reason>` line in
   `<DATA_DIR>\logs\platform-setup.log` names the file and the reason.

## Service install, status and uninstall

Direct HTTPS installs keep the managed portal certificate and key under `<data-dir>`
(`portal-tls.crt`, and `portal-tls.key` with the restricted ACL). The installer stages the
pair and reapplies the key ACL on reinstall/upgrade; replacing those files, the external
paths passed to `install-service`, or submitting a new pair from **Ajustes › General ›
Certificado TLS** (web) / **Ajustes › Servidor › Certificado del portal** (desktop) or
`PUT /api/settings/tls` renews the served certificate without reinstalling or restarting.
A partial or invalid replacement keeps the previous working certificate. The step-by-step
renewal procedure is in [Remote deployment](remote-deployment.md#renew-the-portal-tls-certificate-direct-mode).

The service commands are subcommands of `controld` (`control-plane/cmd/controld/main.go`):

```text
controld install-service [--install-dir <dir>] [--data-dir <dir>] [--http-addr <addr>]
                         [--grpc-addr <addr>] [--agent-binary-dir <dir>]
                         [--advertise-addr <https://host:port>]
                         [--http-tls-cert <file> --http-tls-key <file>]
                         [--http-hosts <list>]
controld status [--data-dir <dir>] [--http-addr <addr>]
controld uninstall-service [--data-dir <dir>] [--keep-data]
controld service --data-dir <dir> ...
```

- `install-service` must run elevated: administrator on Windows, root on Linux
  (`control-plane/internal/svc/platform_windows.go:requirePrivileges`,
  `platform_unix.go:requirePrivileges`). It copies the running executable to the install
  directory (`commands.go:copySelfTo`), creates and starts the service or systemd unit,
  tries to add the Windows firewall rule for the gRPC port (a failure only warns), then
  waits for
  `GET /api/session` to answer `401` (limits under
  [First start after an upgrade](#first-start-after-an-upgrade-index-build))
  (`commands.go:InstallService`, `wait.go:serviceWait`,
  `platform_windows.go:installPlatform`, `platform_unix.go:installPlatform`). On success it
  prints the service name, install directory, data directory, API URL and admin token file.
- `controld service ...` is the entry point the service manager runs. On Windows it cannot
  be started from a console: `this is the service entry point for the Windows Service
  Control Manager and cannot run from a console; run controld in the foreground or use
  controld install-service` (`platform_windows.go:RunService`). On Linux it runs in the
  foreground under systemd (`platform_unix.go:RunService`).
- `status` prints the service state, probes `GET /api/session` on the HTTP address and
  prints the admin token file path, never the token
  (`control-plane/internal/svc/commands.go:Status`). It exits non-zero when neither the
  service is running nor the HTTP API answers.
- `uninstall-service` stops and deletes the service or unit, removes the Windows firewall
  rule, and then removes the data directory unless `--keep-data` is passed
  (`commands.go:UninstallService`, `platform_windows.go:uninstallPlatform`,
  `platform_unix.go:uninstallPlatform`). It refuses to touch a service or unit whose
  command line is not this installation (`svc.OwnsWindowsCommand`, `svc.OwnsUnixCommand`).

The platform setup's `/uninstall` reads the role recorded in `install-role.txt` (legacy
installs count as `full`) and branches (`plan.rs:uninstall_scope`,
`desktop/src/bin/platform_setup/core.rs:uninstall`):

- `full`: calls `controld uninstall-service`, removes the Start Menu shortcuts and TUI
  `PATH` entry, `%APPDATA%\SQL Audit Platform\admin.token`, `api-base.txt`, `server.conf`,
  `server-ca.pem`, the Add/Remove Programs entry and the install directory, and removes the
  data directory unless `/keepdata` is passed. With a recorded IIS install state it also
  removes only installer-owned IIS objects (site, app pool, HTTP.sys SSL binding it created,
  `<DATA_DIR>\iis-site`), restores the prior ARR proxy settings and removes the IIS portal
  firewall rule, leaving the certificate in the Windows store and unrelated IIS sites intact.
- `server`: calls `controld uninstall-service`, removes the data directory unless `/keepdata`
  is passed, the Add/Remove Programs entry and the install directory; `%APPDATA%` is left
  untouched. It applies the same IIS cleanup as `full` when IIS state is recorded.
- `client`: removes the shortcuts, TUI `PATH` entry, `server.conf`, `server-ca.pem`,
  `api-base.txt`, the Add/Remove Programs entry and the install directory; the data
  directory and any local `admin.token` are left untouched. No IIS state is recorded for
  clients.

For Local and Direct installs the portal firewall rule added by the setup is not removed on
uninstall; IIS mode removes the IIS portal rule during uninstall. `controld uninstall-service`
removes the gRPC rule. The install directory is removed file by file, so a running
`sqlaudit-tui.exe` (like any other locked executable there) can block it with
`[FAIL] cannot remove <path>`: close the TUI panel before uninstalling.

### Reset a directory user's MFA enrollment

A directory user who has an active TOTP MFA enrollment and cannot present a TOTP or
unused recovery code (lost device, codes exhausted) cannot sign in: the login answers `401`
`{"error":"mfa_required"}` without a code and `401` `{"error":"mfa_invalid"}` for an
invalid, expired, replayed or consumed code (`403 mfa requires a directory session` is
the answer for token sessions calling the MFA endpoints). To restore access, run the local
recovery command on the control-plane host against the daemon database:

```text
controld mfa-reset --username <user> [--data-dir <dir>] [--db-path <file>]
```

- It deletes the user's `mfa_enrollments` row idempotently, needs no master key, and does
  not create a missing database; `--data-dir`/`--db-path` and `CONTROLD_DATA_DIR`/
  `CONTROLD_DB_PATH` default like the other local commands.
- Output is `MFA reset for <normalized>` or `MFA reset for <normalized> (no enrollment
  found)`; failures log `mfa-reset failed` and exit 1 (see
  [Error surfaces](errors.md)).
- The next directory login of that account is password-only again; the user can re-enroll
  from Ajustes › Seguridad › MFA. The admin token remains the break-glass credential and
  never requires MFA.

## Install an agent on a database server

Agents are provisioned from an instance record in the running control plane
(`POST /api/instances`); the self-contained installer is
`GET /api/instances/{id}/agent-installer?os=windows|linux` and the manual ZIP bundle is
`GET /api/instances/{id}/agent-bundle?os=...` (`control-plane/internal/api/factory.go`;
payload contents in [deployment.md](../architecture/deployment.md), "Agent deployment").

Run the generated agent installer:

```text
sqlaudit-agent-setup.exe /quiet [/installdir=<dir>] [KEY=VALUE ...]
```

Its options are the same `/x`, `--x`, `-x` spellings as the platform installer
(`desktop/src/bin/setup/args.rs`): `/quiet` (`/q`, `/silent`), `/installdir=<dir>`,
`/extract=<dir>`, `/lang=<es|en>` (`--lang`, `-lang`) and `KEY=VALUE` overrides.
The language precedence is `--lang` > `SQLAUDIT_LANG` > `es`; invalid values fall
back to `es`. In quiet mode every `KEY=VALUE` is written into
the extracted `agent.conf` before the install (`desktop/src/bin/setup/quiet.rs:pipeline`),
then it runs:

```text
agent-bin --config <agent.conf> --check
agent-bin install --config <agent.conf> [--install-dir <dir>]
```

(`desktop/src/bin/setup/core.rs:check_args`, `core.rs:install_args`). The log is
`%TEMP%\sqlaudit-agent-setup.log`, copied to `<INSTALL_DIR>\logs\agent-setup.log`
(`quiet.rs:run`, `core.rs:persist_agent_log`).

Manual equivalent on the database server:

```text
agent-bin install --config <agent.conf> [--install-dir <dir>] [--skip-check]
agent-bin status [--instance <id>]
agent-bin uninstall [--instance <id>] [--quiet] [--keep-data]
```

- `install` requires privileges, checks that the TLS files named by `agent.conf` exist,
  stages the files under `<dir>.staging`, runs the configuration check against the staged
  copy unless `--skip-check`, stops an owned service, moves the files into place, and
  registers and starts the service (`agent/crates/agent-bin/src/install.rs:install`). The
  service must stay Running/active for about 4 s after starting (bounded polls) or the
  install fails. A failed check leaves the existing installation untouched.
- Default install directories are per instance: `C:\Program Files\SQL Audit Platform\agent\<suffix>` on
  Windows and `/opt/sql-audit-platform/agent/<suffix>` on Linux; the service is `SqlAuditAgent$<suffix>` or
  `sqlaudit-agent-<suffix>.service`, so several instances can share one host
  (`agent/crates/agent-bin/src/plan.rs`; see
  [several instances on one host](runbooks/reinstall-an-agent.md#several-instances-on-one-host)).
- `status` prints the service state and the last heartbeat line from the log.
- `uninstall --keep-data` keeps only the buffer, its `.tmp` and the cursor files; without it
  the install directory (binary, `agent.conf`, certificates, logs) is removed
  (`install.rs:uninstall`, `plan.rs:is_data_file`).

**Agent upgrade.** Generate a fresh installer from the control plane (it embeds the current
agent binary) and run it again, or re-run `agent-bin install` against an owned installation;
`install` replaces the service only when it belongs to this agent (`install.rs:ensure_owned`).

The manual bundle's `install-windows.ps1` registers the service with the same command line (`agent-bin.exe service
--config <agent.conf>`) and recovery actions, including restart after an exit with an error. Both
`install-windows.ps1` and `install-systemd.sh` require the new service to stay Running/active for about 4 s
before accepting the install; if it stops during that hold they roll back the partial new install and restart
a migrated legacy service. A service registered by
an older script lacks the `service` subcommand and does not start: run the `install-windows.ps1` of a fresh bundle
again, which deletes and recreates that instance's service.

## Rollback

### 1. Keep a backup before upgrading

The console's backup action calls `POST /api/backup` with a JSON body
`{"passphrase": "..."}` (admin token required; 12 to 1024 characters)
(`control-plane/internal/api/storage.go:handleBackup`). It returns an encrypted
`sqlaudit-backup-<UTC yyyyMMdd-HHmmss>.sqlbackup` containing `controld.db`, `ca.crt`,
`ca.key.enc`, `master.key` and `manifest.json` (`storage.go:BuildBackupArchive`,
`control-plane/cmd/controld/restore.go`). The snapshot and the ZIP are built on disk in a
private `backup-staging-*` directory inside the data directory and encrypted in streaming
format version 2 (`backup.EncryptFile`, 1 MiB chunks) to a temp file streamed as the
response; there is no in-memory size cap and the limits are disk space and the filesystem;
staging and temp files are removed on every path. Version 2 files require `controld` 0.1.65
or newer to restore; legacy version 1 files and plain `.zip` backups still restore.

Scheduled backups in Settings → Backups can also provide automatic restore points: the same
encrypted archive format is written into the configured destination, keeping the newest
`retention_count` platform files, using `CONTROLD_BACKUP_PASSPHRASE` as the passphrase
(`control-plane/internal/api/backup_schedule.go:RunBackup`; see
[back up and restore](runbooks/backup-and-restore.md)).

### 2. Binary rollback

Keep the data, reinstall the previous version:

```text
sqlaudit-platform-setup-<previous>.exe /uninstall /keepdata
sqlaudit-platform-setup-<previous>.exe
```

`/uninstall /keepdata` calls `controld uninstall-service --data-dir <dir> --keep-data`
(`desktop/src/bin/platform_setup/plan.rs:uninstall_service_args`), and the second command
installs the older binaries against the same data directory.

> Inferred: this two-step sequence is the binary rollback; the setup stub has no rollback
> command of its own, it only uninstalls and installs.

If the newer binary already migrated the database and the older one cannot read it, restore
a data backup taken before the upgrade instead (next section).

### 3. Data restore

```text
controld restore-backup <file> --data-dir <dir> --force
```

- The passphrase comes from `--passphrase-file`, then `CONTROLD_BACKUP_PASSPHRASE`, then a
  no-echo prompt on a terminal (`restore.go:backupPassphrase`).
- `--force` is required when `<data-dir>/controld.db` already exists
  (`restore.go:restoreEntries`).
- Encrypted files (version 1 or 2) are stream-decrypted to a temporary file removed on exit;
  the backup's manifest and SHA-256 hashes are verified before anything is written; a wrong
  passphrase or a modified file fails and leaves the data directory untouched. Entries are
  staged, fsynced, and the existing directory is moved to
  `<data-dir>.pre-restore-<UTC yyyyMMdd-HHmmss>` (printed) before the restored copy is
  renamed into place (`restore.go:restoreEntries`, `restore.go:restoreBackupCommand`).
- Plain legacy `.zip` backups still restore with a warning that they contain unencrypted
  keys; passing a passphrase for one is an error (`restoreBackupCommand`).
- Afterwards start the service, or restart it if it is running: the command prints these
  next steps.

> Inferred: stop the control-plane service before restoring, because the restore renames
> the whole data directory while the daemon holds the database open.

### What uninstall removes

| Command / role | Removes | `--keep-data` / `/keepdata` keeps |
|---|---|---|
| `controld uninstall-service` | service or unit, Windows firewall rule, data directory | data directory (database, CA key, master key, admin token) |
| platform setup `/uninstall` (`full`) | the above plus install directory, Start Menu shortcuts, TUI `PATH` entry, `%APPDATA%\SQL Audit Platform\admin.token`, `api-base.txt`, `server.conf`, `server-ca.pem`, Add/Remove Programs entry; in IIS mode installer-owned IIS site/pool/SSL binding/physical dir, ARR prior state restored and IIS portal firewall rule removed | data directory; in IIS mode certificate in the Windows store and unrelated IIS sites |
| platform setup `/uninstall` (`server`) | service, data directory, install directory, Add/Remove Programs entry; leaves `%APPDATA%` untouched; in IIS mode installer-owned IIS site/pool/SSL binding/physical dir, ARR prior state restored and IIS portal firewall rule removed | data directory; in IIS mode certificate in the Windows store and unrelated IIS sites |
| platform setup `/uninstall` (`client`) | install directory, shortcuts, TUI `PATH` entry, `server.conf`, `server-ca.pem`, `api-base.txt`, Add/Remove Programs entry; leaves data directory and `admin.token` | no data directory is created or removed |
| `agent-bin uninstall` | agent service, install directory (binary, `agent.conf`, certificates, logs) | buffer, cursor and `.tmp` files |

## Verify after a deploy

- `controld status` shows the service state and `HTTP http://127.0.0.1:8080/api/session: up
  (HTTP 401)` (or `200`); `install-service` itself waits for that `401` before reporting
  success (`control-plane/internal/svc/commands.go`).
- `agent-bin status` shows the agent service state and its last heartbeat
  (`agent/crates/agent-bin/src/install.rs:status`).
- Installer logs: `%TEMP%\sqlaudit-platform-setup.log` and
  `<DATA_DIR>\logs\platform-setup.log` for the host; `%TEMP%\sqlaudit-agent-setup.log` and
  `<INSTALL_DIR>\logs\agent-setup.log` for an agent.
- In IIS mode, `appcmd list site "SQL Audit Platform"` and `appcmd list apppool "SQL Audit
  Platform Pool"` show the owned objects, `netsh http show sslcert
  hostnameport=<public-host>:443` shows the certificate binding, `appcmd list config
  -section:system.webServer/proxy` shows ARR settings, and `curl.exe -i
  https://<public-host>/api/session` should answer `401` (or `200`); the full checklist is in
  [Remote deployment](remote-deployment.md#verify-the-iis-deployment).

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- Whether `/keepdata` should become the default for uninstall is not decided; today the
  data directory (database, keys and token) is removed unless it is passed
  (owner: operations).
- Upgrading an agent while its control plane is unreachable is not documented; the
  supported offline path is TBD (owner: operations).
- Linux host packaging beyond `controld install-service` is undecided; see the Open
  questions in [deployment.md](../architecture/deployment.md).
