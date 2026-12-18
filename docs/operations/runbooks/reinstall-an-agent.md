---
title: Runbook - reinstall or upgrade an agent
owner: TBD
sources:
  - agent/crates/agent-bin/src/install.rs
  - agent/crates/agent-bin/src/plan.rs
  - agent/crates/agent-bin/src/main.rs
  - agent/crates/agent-bin/src/check.rs
  - agent/crates/agent-bin/src/platform_windows.rs
  - agent/crates/agent-bin/src/platform_unix.rs
  - control-plane/internal/factory/installer.go
  - control-plane/internal/factory/prepare.go
  - control-plane/internal/api/factory.go
  - control-plane/internal/api/auth.go
  - desktop/src/bin/setup/args.rs
  - desktop/src/bin/setup/core.rs
  - desktop/src/bin/setup/quiet.rs
verified: da83a80
status: current
---

# Reinstall or upgrade an agent

The agent on a database server is a service installed from a control-plane-generated
installer or bundle. Reinstalling replaces its binary, configuration and credentials and
restarts the service; in an in-place reinstall the on-disk event buffer stays in the install
directory. Where the agent runs and its
directories are in [deployment](../../architecture/deployment.md); the instance and
certificate lifecycle is in
[instances and certificates](../../features/instances-and-certificates/README.md); every
`agent.conf` key is in [configuration](../config.md).

## When to use it

- Upgrade the agent to the binary embedded in a freshly generated installer.
- Repair a broken installation or `agent.conf`, or move the install to another directory.
- Replace credentials after a revocation ([revoke an agent](revoke-an-agent.md)) or a lost
  certificate.
- Not for changing SQL Server connection settings: update the instance record first
  (`PATCH /api/instances/{id}`, `control-plane/internal/api/factory.go:handleUpdateInstance`),
  then download a new installer, because `agent.conf` is rendered from the stored instance
  (`control-plane/internal/factory/prepare.go:agentConf`).

## Prerequisites

- Admin access to the control plane: bundle and installer downloads are admin-only
  (`control-plane/internal/api/auth.go:accessInstances`,
  `control-plane/internal/api/factory.go:handleInstanceSub`).
- An existing instance record (`GET /api/instances`).
- A reachable control plane and SQL Server: the install check probes both
  (`agent/crates/agent-bin/src/check.rs:run`). When either is unreachable, `--skip-check` is
  the documented escape.
- Administrator on Windows or root on Linux: `install` calls
  `platform::require_privileges` (`agent/crates/agent-bin/src/install.rs:install`). Exact
  messages are in [errors](../errors.md).
- The existing service must belong to this agent; a foreign service is never touched
  (`install.rs:ensure_owned`).

## Procedure

### 1. Download the installer (or the bundle)

```sh
curl -sS -OJ "http://127.0.0.1:8080/api/instances/<id>/agent-installer?os=windows" \
  -H "Authorization: Bearer $SQLAUDIT_ADMIN_TOKEN"
```

- `os` must be `windows` or `linux`, otherwise `os must be windows or linux`
  (`control-plane/internal/api/factory.go:serveInstaller`).
- Windows: `sqlaudit-agent-setup-<id>.exe`; Linux: `sqlaudit-agent-<id>.run`
  (`serveInstaller`).
- The manual alternative is the bundle: `GET /api/instances/{id}/agent-bundle?os=...`,
  returned as `sqlaudit-agent-<id>-<os>.zip` (`handleInstanceSub`).
- Both paths mint a new client certificate and record it, which clears a previous
  instance revocation (`prepareMaterial` -> `ca.IssueClientCert` ->
  `store.RecordCertificate`).

### 2. Run the installer

Windows, from an elevated prompt:

```text
sqlaudit-agent-setup-<id>.exe /quiet [/installdir=<dir>] [KEY=VALUE ...]
```

Linux, as root:

```sh
sudo sh ./sqlaudit-agent-<id>.run [--quiet] [--extract <dir>] [KEY=VALUE ...]
```

- `/x`, `--x` and `-x` are equivalent spellings; `/quiet` (`/q`, `/silent`), `/installdir=`,
  `/extract=` and `KEY=VALUE` overrides are parsed by `desktop/src/bin/setup/args.rs:parse`.
- Without `/quiet` the Windows setup opens the wizard; `/quiet` never opens a window
  (`desktop/src/bin/setup/main.rs`).
- The quiet pipeline writes every `KEY=VALUE` into the extracted `agent.conf`, runs
  `agent-bin --config <conf> --check`, then `agent-bin install --config <conf>
  [--install-dir <dir>]` (`desktop/src/bin/setup/quiet.rs:pipeline`,
  `desktop/src/bin/setup/core.rs:check_args`, `core.rs:install_args`).
- The Linux `.run` header must run as root unless `--extract` is given; it applies the
  overrides (`unknown variable: <KEY>` for a key that is not in `agent.conf`), then runs
  `./agent-bin --config agent.conf --check` and `./agent-bin install --config agent.conf`
  (`control-plane/internal/factory/installer.go:linuxRunHeader`).
- Logs: `%TEMP%\sqlaudit-agent-setup.log`, copied to `<INSTALL_DIR>\logs\agent-setup.log`
  (`quiet.rs:run`, `core.rs:persist_agent_log`). The Linux installer writes to the terminal.

### 3. Or install manually from an extracted payload

```text
agent-bin install --config <dir>/agent.conf [--install-dir <dir>] [--skip-check]
agent-bin status
```

`install` (`agent/crates/agent-bin/src/install.rs:install`):

1. Requires privileges, loads the config, and requires `client.crt`, `client.key` and
   `ca.crt` to exist (`client certificate <path> not found`, `client key ...`,
   `CA certificate ...`).
2. Plans a fixed layout in the install directory: `agent-bin[.exe]`, `agent.conf`,
   `client.crt`, `client.key`, `ca.crt` (`agent/crates/agent-bin/src/plan.rs:plan_install`).
   `TLS_CERT`, `TLS_KEY` and `TLS_CA` lines in the installed config are rewritten to those
   fixed names (`plan.rs:rewrite_tls_paths`).
3. Refuses a service it does not own (`ensure_owned`).
4. Stages everything in `<install-dir>.staging`, restricts the directory, and runs the check
   on the staged config unless `--skip-check` is given (`stage_and_check`). A failed check
   prints `the configuration failed the check; nothing was installed or changed (fix
   agent.conf or pass --skip-check)` and leaves the old installation untouched.
5. Stops and removes the owned service, renames the staged files into place, registers and
   starts the service, then prints the service name, directory, config path, version and the
   uninstall command (`install`).

### Service, directories and config file

| Item | Windows | Linux | Source |
|---|---|---|---|
| Service | `SqlAuditPlatformAgent` | `sqlaudit-platform-agent.service` | `agent/crates/agent-bin/src/plan.rs:SERVICE_NAME`, `UNIT_NAME` |
| Default install directory | `C:\Program Files\SQL Audit Platform\agent` | `/opt/sql-audit-platform/agent` | `plan.rs:WINDOWS_DEFAULT_DIR`, `UNIX_DEFAULT_DIR` |
| Legacy directory, still recognized | `C:\Program Files\SQL Audit Platform Agent` | `/opt/sqlaudit-platform-agent` | `plan.rs:LEGACY_WINDOWS_DEFAULT_DIR`, `LEGACY_UNIX_DEFAULT_DIR` |
| Config file | `<dir>\agent.conf` | `<dir>/agent.conf` | `plan.rs:CONF_NAME` |
| Executable | `agent-bin.exe` | `agent-bin` | `plan.rs:exe_name` |
| Buffer and cursor (kept by `--keep-data`) | `audit-buffer.dat`, `audit-buffer.dat.*`, `audit-buffer.tmp` | same | `plan.rs:is_data_file`; `BUFFER_PATH` in [configuration](../config.md) |

The Windows service command line is `"<dir>\agent-bin.exe" service --config
"<dir>\agent.conf"` (`plan.rs:windows_bin_path`); the systemd unit runs `ExecStart=<dir>/agent-bin
service --config <dir>/agent.conf` with `Restart=always` (`plan.rs:systemd_unit`). The
Windows install also registers an Add/Remove Programs entry under
`HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\SqlAuditPlatformAgent`
(`plan.rs:uninstall_key`) and restart-on-failure actions (`platform_windows.rs:register_and_start`).

`agent.conf` is the only file an operator edits (`readmeText` in
`control-plane/internal/factory/prepare.go`). Its keys, defaults and precedence are in
[configuration](../config.md); relative TLS and buffer paths resolve against the config
file's directory (`agent/crates/agent-bin/src/config.rs`). A reinstall from an extracted
payload copies that `agent.conf` over the installed one and rewrites its TLS paths
(`plan_install`, `rewrite_tls_paths`).

### Reinstall over an existing installation

Running the installer again is the upgrade path. `install` detects the owned service
(including one in a legacy directory), stops it, swaps the files and restarts the service
(`install.rs:install`, `owned_dirs`). The buffer is not part of the copy plan, so it stays in
the install directory across the swap.

> Inferred: `install` targets `--install-dir` or the current default, not necessarily the
> directory the old service runs from. Upgrading an installation that lives in a legacy or custom
> directory without `--install-dir` therefore installs into the default directory and leaves
> the old buffer behind. Pass `--install-dir <current dir>` (or `/installdir=`) to upgrade in
> place.

## Verify

- `agent-bin status` prints `Service SqlAuditPlatformAgent: <state>` and `Last heartbeat:
  <line>` (or `Last heartbeat: none recorded yet`); it exits 0 only when the service is
  running (`install.rs:status`). The printed label is `plan::SERVICE_NAME` on both
  platforms; on Linux the state comes from `sqlaudit-platform-agent.service`
  (`platform_unix.rs:service_state`).
- `agent-bin status` is the supported check; the service manager shows the same service
  (`SqlAuditPlatformAgent` / `sqlaudit-platform-agent.service`, `plan.rs`).
- `GET /api/agents` shows the agent online within the 2-minute window
  ([states](../../features/instances-and-certificates/states.md)).
- The agent log contains `connected to controld`, the marker `status` searches for
  (`plan.rs:last_heartbeat`, `client.rs:Reporter::connect`).

## Roll back or escape

- Check failure before the swap: nothing changed. Fix `agent.conf`, or rerun with
  `--skip-check` when the failure is environmental (SQL Server or control plane
  unreachable).
- After a successful swap: `agent-bin uninstall [--quiet] [--keep-data]`, then run the
  previous installer again. `--keep-data` keeps the buffer, its `.tmp` and the cursor files
  (`plan.rs:is_data_file`); without it the whole install directory (binary, config,
  certificates, logs) is removed (`install.rs:uninstall`).
- Keep the previous installer until the new agent has sent a heartbeat.
- A foreign service is not a rollback case: stop and inspect it; `install` refuses to modify
  it and changes nothing (`ensure_owned`).

## Known failure modes

| Symptom | Cause | What to do |
|---|---|---|
| `service SqlAuditPlatformAgent already exists but does not belong to this agent (its binary is <path>); refusing to modify it. Nothing was changed` | The service name is held by another product or an unrecognized directory (`ensure_owned`) | Inspect the binary path; remove it only if it is a stale agent of yours |
| `the configuration failed the check; nothing was installed or changed (fix agent.conf or pass --skip-check)` | The staged `--check` failed: SQL Server or controld unreachable, bad audit path, bad TLS files (`check.rs:run`) | Fix the cause, then retry; use `--skip-check` only for an environmental failure |
| `client certificate <path> not found`, `client key ...`, `CA certificate ...` | TLS files missing or wrong paths (`install.rs:install`) | Extract the full payload or fix `TLS_*` |
| `config file <path> not found` / `install needs --config <path>` | Wrong `--config` (`parse_install_args`) | Pass the extracted `agent.conf` |
| `this command requires administrator privileges: run this command from an elevated prompt (Run as administrator)` / `this command requires root privileges: re-run it with sudo` | Not elevated (`platform_windows.rs`/`platform_unix.rs:require_privileges`) | Rerun elevated |
| `the service did not reach Running; see <dir>\logs\agent.log` / `the service did not become active; see journalctl -u sqlaudit-platform-agent.service` | The service started but crashed (`platform_windows.rs`/`platform_unix.rs:register_and_start`) | Read the named log |
| `unknown or incomplete option: <name>` / `unrecognised argument: ...` | Bad installer argument (`desktop/src/bin/setup/args.rs:parse`) | Use `/quiet`, `/installdir=`, `/extract=` or `KEY=VALUE` |
| `this installer must run as root` | Linux `.run` without root and without `--extract` (`installer.go:linuxRunHeader`) | Use `sudo`, or `--extract <dir>` only to unpack |
| `unknown variable: <KEY>` | Override key not present in `agent.conf` (`installer.go:linuxRunHeader`) | Use a documented key ([configuration](../config.md)) |
| `clearing leftover staging directory <dir>.staging` | A previous failed install left the staging directory (`stage_and_check`) | None; it is removed automatically |
| Renewal answers `ResourceExhausted` right after a reinstall | A fresh issuance counts toward the 24-hour renewal rate limit (`store.RecordRenewedClientCert`; see [states](../../features/instances-and-certificates/states.md)) | Wait for the window or issue again |

Agent command errors are also catalogued in [errors](../errors.md).

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- Should the legacy install directories be retired? `TBD (owner: agent maintainer)`.
- The bundle's `install-windows.ps1`/`install-systemd.sh` and `agent-bin install`
  (`control-plane/internal/factory/prepare.go:systemdInstallScript`,
  `windowsInstallScript`) create different services; which path is supported is tracked in
  the [feature overview](../../features/instances-and-certificates/README.md#open-questions).
