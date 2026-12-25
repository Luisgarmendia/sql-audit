---
title: SQL Server on Linux
owner: TBD
sources:
  - agent/crates/agent-core/src/host_os.rs
  - agent/crates/agent-core/src/audit_paths.rs
  - agent/crates/agent-core/src/audit_health.rs
  - agent/crates/agent-core/src/sqlserver.rs
  - control-plane/internal/factory/scripts.go
verified: db5df24
status: current
---

# SQL Server on Linux

The agent can audit a SQL Server that runs on Linux, from a Windows or a Linux
agent host. Path style follows the OS of the **SQL Server host**, not the OS of
the agent, because SQL Server reads and writes the audit files.

## How the agent decides

Once per SQL connection the agent asks the server for its OS
(`sys.dm_os_host_info.host_platform`, SQL Server 2017+). When the DMV is missing
or denied it falls back to `SERVERPROPERTY('HostPlatform')` and the `@@VERSION`
banner (`... on Linux (Ubuntu ...)`). When nothing says Linux, the host is
treated as Windows (servers before 2017 only run on Windows).
Code: `agent/crates/agent-core/src/host_os.rs`.

| SQL Server host | Audit pattern the agent builds from `log_file_path` |
|---|---|
| Windows | `<folder>\*.sqlaudit` (trailing `\` or `/` removed, UNC prefix kept) |
| Linux | `<folder>/*.sqlaudit` (trailing `/` removed) |

This applies to AUTO discovery (`AUDIT_PATH=AUTO`), the audit health matching and
the pattern hints of `--check`. An explicit `AUDIT_PATH` is used as written, so a
Linux server takes POSIX patterns: `AUDIT_PATH=/var/opt/mssql/audit/*.sqlaudit`.

## Free disk in audit health

Health reports the free space of the volume that holds the audit folder, as
SQL Server lists it in `sys.dm_os_enumerate_fixed_drives`.

- Windows: the drive letter of the pattern; UNC paths are omitted.
- Linux: the **longest listed path that is a prefix of the audit folder**
  (component-wise: `/var/opt/mssql` covers `/var/opt/mssql/audit`, not
  `/var/opt/mssqlx`). Linux SQL Server lists mount points in `fixed_drive_path`
  (for example `/`); this is the behavior the agent relies on and it has not been
  verified on every build. When the DMV returns nothing, only drive-like
  paths, or no prefix of the folder, the disk fields are omitted (no error: the
  health message has no field for the reason).

## Audit folder permissions (Linux)

SQL Server runs as the `mssql` user and writes the files, so the folder must
exist and belong to it before the audit is created:

```bash
sudo mkdir -p /var/opt/mssql/audit
sudo chown mssql:mssql /var/opt/mssql/audit
sudo chmod 750 /var/opt/mssql/audit
```

The agent never touches the files directly; it reads them through
`sys.fn_get_audit_file` with its SQL login, so the agent host needs no access to
this folder. The login needs the same permissions as on Windows
(`CONTROL SERVER` or `ALTER ANY SERVER AUDIT` + `VIEW SERVER STATE`).

## Factory

The generated `server-audit` script (see
[flows](../features/instances-and-certificates/flows.md#sql-server-on-linux))
uses a POSIX `audit_path`/`audit_dir` as written. With neither set it chooses the
folder at run time: `/var/opt/mssql/audit/` on Linux and `D:\SqlAudit\` on Windows.
The script never writes, replaces or removes the audit `WHERE` predicate; an
existing filter is left untouched, and excluded events are still written to the
audit files (the agent alone filters them in its query).
