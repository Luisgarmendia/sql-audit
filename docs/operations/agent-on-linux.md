---
title: SQL Audit agent on Linux
owner: TBD
sources:
  - control-plane/internal/factory/systemd_unit_test.go
  - control-plane/internal/factory/install_templates.go
  - agent/crates/agent-bin/src/plan.rs
  - agent/crates/agent-bin/src/install.rs
  - agent/crates/agent-bin/src/secret.rs
verified: db5df24
status: current
---

# SQL Audit agent on Linux

The agent runs on Linux as a hardened systemd service under a dedicated account.
It can audit SQL Server on Linux or on Windows (see [sql-server-on-linux.md](sql-server-on-linux.md)).

## Install

Run as root from a folder holding `agent-bin`, `agent.conf`, `client.crt`, `client.key`, `ca.crt`
(the factory bundle also ships `install-systemd.sh`, which installs the same unit):

```sh
sudo ./agent-bin install --config ./agent.conf        # add --skip-check to skip the connection check
```

`install` checks the configuration first and changes nothing if the check fails. It then:

1. creates the `sqlaudit` group and system user (no login shell, home = install dir) when missing;
2. copies the files into `/opt/sql-audit-platform/agent/<instance>` (or `--install-dir`);
3. hands the directory and everything in it to `sqlaudit:sqlaudit` (the executable stays `root`, mode 0755);
4. writes `/etc/systemd/system/<unit>.service`, enables it and restarts it, failing unless it becomes active.

Check with `systemctl status <unit>` or `sudo sqlaudit-agent status`; logs are in `journalctl -u <unit>`.
Remove with `sudo sqlaudit-agent uninstall [--keep-data]` (add `--instance <id>` when the host has
several).

Manage the installed agent only with `sudo sqlaudit-agent ...`, never `sudo <install dir>/agent-bin`:
the install directory is writable by the `sqlaudit` account, so that would run as root a file the
service account can replace. See [agent-console.md](agent-console.md).

## The service user and hardening

The unit is the one the factory template writes (`control-plane/internal/factory/systemd_unit_test.go` pins it;
`plan.rs` has the same list and a test that compares them). Only `ExecStart` differs: it starts `agent-bin service`.
On Linux both forms run the same foreground agent, so the unit of `install-systemd.sh` restarts it the same way.

| Setting | Value |
|---|---|
| `User` / `Group` | `sqlaudit` |
| `NoNewPrivileges` | `true` |
| `ProtectSystem` | `strict` (the whole file system is read-only for the service) |
| `ProtectHome` | `true` |
| `PrivateTmp` | `true` |
| `ReadWritePaths` | the install directory only |
| `Restart` / `RestartSec` | `always` / `5` |

Everything the agent writes must therefore live in the install directory: buffer, cursor, rules, logs, the
update area (`agent-update/`) and the key. A `BUFFER_PATH` outside it will not be writable; keep the default.

Owned by `sqlaudit` (mode 0600 for files, 0750 for the directory): the directory, `agent.conf`, `client.crt`,
`client.key`, `ca.crt`, `agent.key.secret`, the buffer and cursor files and the state folders.

## SQL login and encrypted password

Linux supports SQL authentication (`SQL_AUTH=sql`, `SQL_USER`, `SQL_PASSWORD`); `windows` authentication is
Windows-only. The password is never kept in plain text:

- On `install`, a plain `SQL_PASSWORD=` in the supplied `agent.conf` is replaced in the installed copy by
  `SQL_PASSWORD_ENC=v1:...` (AES-256-GCM). The key is a random per-host file, `agent.key.secret`, created in the
  install directory with mode 0600 and owned by `sqlaudit`. Your original file is not modified: delete it (it still
  holds the plain password) once installed.
- An `agent.conf` that already has `SQL_PASSWORD_ENC` installs as is; the key found next to it, or in the install
  directory, is reused so the password still decrypts.
- The password and key are never printed or logged. If the key file is lost, set `SQL_PASSWORD` again and reinstall.
  Details: [config.md](config.md).

## Upgrade from a root-run install

An install made by an older agent ran as root with a root-owned folder. From the new release package run
`sudo ./agent-bin install --config <installed agent.conf or a new one>` again (same instance):

- the service is stopped, the files replaced, the account created and the whole directory (buffer, cursor, config,
  keys) re-owned by `sqlaudit` **before** the unit is rewritten and restarted, so the service can read and write them;
- buffer and cursor are kept, the password is converted to the encrypted form, and rerunning changes nothing more.

## Self-update under systemd

The agent downloads and verifies the new binary into `<install dir>/agent-update/`, then swaps it:
the running `agent-bin` is renamed (`agent-bin.replaced`), the staged file renamed into place, with a verified
`agent-bin.previous` copy kept for rollback. All of these are in the install directory, which is `sqlaudit`-owned
and in `ReadWritePaths`, so the swap works under `ProtectSystem=strict` (a unit test pins that the update area and
the executable's folder are inside `ReadWritePaths`). The staged file is made executable (0755) before it is
probed with `--version`.

The restart is done by systemd, not by the agent: after the swap the agent exits with an error and
`Restart=always` starts the new binary after `RestartSec=5`. A new binary that does not confirm a heartbeat
(3 starts or 10 minutes) is rolled back to `agent-bin.previous` the same way. See
[agent-update.md](agent-update.md) and [update-troubleshooting.md](update-troubleshooting.md).
