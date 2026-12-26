---
title: Instances and certificates — flows
owner: TBD
sources:
  - control-plane/internal/api/factory.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/factory/register.go
  - control-plane/internal/factory/prepare.go
  - control-plane/internal/factory/installer.go
  - control-plane/internal/ca/ca.go
  - control-plane/internal/store/certificates.go
  - control-plane/internal/store/renewal.go
  - control-plane/internal/ingest/tls.go
  - control-plane/internal/ingest/renewal.go
  - control-plane/internal/ingest/ingest.go
  - control-plane/cmd/controld/main.go
  - agent/crates/agent-bin/src/install.rs
  - agent/crates/agent-core/src/client.rs
verified: e66b5fc
status: current
---

# Flows

Five flows: registering an instance, issuing credentials, installing the agent,
heartbeat and renewal, and revocation. All HTTP flows require an authenticated
admin unless stated (see [the HTTP API](../../api/http.md)).

## Register an instance

`POST /api/instances` (`control-plane/internal/api/factory.go:handleCreateInstance`
→ `control-plane/internal/factory/register.go:Register`).

```mermaid
sequenceDiagram
    autonumber
    actor A as Admin
    participant API as HTTP API
    participant F as factory
    participant S as store (instances)

    A->>API: POST /api/instances (JSON)
    API->>API: authenticate, policy accessReadOnly
    alt factory not configured
        API-->>A: 503 agent factory is not configured
    else Content-Type not application/json
        API-->>A: 415 content type must be application/json
    else body over 64 KiB
        API-->>A: 413 request body too large
    else unknown field or bad JSON
        API-->>A: 400 invalid JSON body
    end
    API->>F: Register(store, masterKey, InstanceInput)
    F->>F: validateInput (id, name, host, port, categories, audit_path, sql_auth)
    alt invalid input
        F-->>API: *ValidationError
        API-->>A: 400 exact validation message
    end
    F->>F: sealSecret(masterKey, sql_password)
    F->>S: CreateInstance(InstanceRecord)
    alt id already exists
        S-->>F: ErrInstanceExists
        API-->>A: 409 instance already exists
    else other store error
        API-->>A: 500 internal server error
    end
    S-->>API: row inserted
    API-->>A: 201 createdInstanceResponse (no password field)
```

Validation messages are the exact strings in `validateInput`, for example
`engine must be sqlserver, got %q`, `host must not be empty`,
`port must be between 1 and 65535, got %d`,
`sql_username is required when sql_auth is sql` (PATCH only) and
`audit_path must be a file pattern such as F:\SQLAudit\*.sqlaudit (not just the folder)`.
The SQL password is never echoed: `createdInstanceResponse` has no password or
ciphertext field (`control-plane/internal/api/factory.go:createdInstanceResponse`).

`PATCH /api/instances/{id}` runs the same validation on the merged record after
`GetInstance`; a missing id is 404 `instance not found` (`sql.ErrNoRows`).

## Issue agent credentials (bundle or installer)

`GET /api/instances/{id}/agent-bundle?os=windows|linux`
(`factory.go:handleInstanceSub`) and
`GET /api/instances/{id}/agent-installer?os=...`
(`factory.go:serveInstaller`) share `factory.prepareMaterial`.

```mermaid
sequenceDiagram
    autonumber
    actor A as Admin
    participant API as HTTP API
    participant F as factory
    participant CA as ca.CA
    participant S as store

    A->>API: GET /api/instances/{id}/agent-bundle?os=windows
    API->>API: authenticate, policy accessInstances (admin)
    alt os missing or other
        API-->>A: 400 os must be windows or linux
    end
    API->>S: GetInstance(id)
    alt unknown instance
        API-->>A: 404 instance not found
    end
    API->>API: read &lt;agent-binary-dir&gt;/agent-bin(.exe)
    alt binary missing
        API-->>A: 503 agent binary not available: expected &lt;path&gt;
    end
    API->>F: PrepareAgent(...)
    F->>F: validateOptions (https advertise addr, binary name)
    F->>S: GetInstance(id) again
    F->>F: validateID(id)
    F->>F: agentConf(decrypt SQL password in memory)
    F->>CA: IssueClientCert(identity = id)
    CA->>CA: validateIdentity, sign, record
    CA->>S: RecordCertificate (insert, clear instance revocation)
    alt recording fails
        CA-->>F: record certificate: ...
        F-->>API: error
        API-->>A: 500 failed to prepare agent bundle
    end
    CA-->>F: certPEM, keyPEM
    F->>F: writeZip (binary, client.crt, client.key, ca.crt,<br/>agent.conf, install scripts, setup-sql-audit.sql, README.txt)
    alt ZIP write fails
        F-->>API: error (certificate already recorded)
        API-->>A: 500 failed to prepare agent bundle
    end
    API-->>A: 200 application/zip, attachment sqlaudit-agent-&lt;id&gt;-&lt;os&gt;.zip, Cache-Control no-store
```

Differences of the other two issue paths:

- **Installer** (`factory.PrepareInstaller`): the same `prepareMaterial`, then a
  Windows payload of `setup stub + ZIP + 16-byte trailer` (u64 little-endian
  payload length plus `SQLAUDT1`) or a Linux `#!/bin/sh` header followed by a
  tar.gz payload after the `__SQLAUDIT_PAYLOAD__` marker. The setup stub is read
  from `<agent-binary-dir>/sqlaudit-agent-setup.exe`; if it is missing the
  answer is 503 `setup stub not available: expected <path>`. File name:
  `sqlaudit-agent-setup-<id>.exe` (`application/vnd.microsoft.portable-executable`)
  or `sqlaudit-agent-<id>.run` (`application/x-sh`).
- **CLI** (`controld issue-agent --instance-id <id> --out <dir> [--data-dir]
  [--db-path]`, `control-plane/cmd/controld/main.go:issueAgent`): opens the
  daemon database without creating it (`store.OpenExisting`), requires the
  instance, then `ca.WriteAgentFiles` writes `client.crt`, `client.key` (0600)
  and `ca.crt` all-or-nothing: it refuses existing files
  (`client.crt already exists in <dir>`), stages and syncs every file, renames
  them into place, records the certificate only afterwards, and removes the
  installed files if recording fails. Flags default to `CONTROLD_DATA_DIR` /
  `CONTROLD_DB_PATH` (or `<data-dir>/controld.db`); missing flags give
  `--instance-id and --out are required`.

Because recording a client certificate clears the instance's revocation,
downloading a bundle/installer or running `issue-agent` is also how a revoked
agent is re-enabled (the older serials stay revoked).

## Agent install

The Windows installer runs the setup stub (elevated), the Linux installer runs
as root; both unpack the payload and call the embedded `agent-bin`.

```mermaid
sequenceDiagram
    autonumber
    actor O as Operator (root/admin)
    participant I as installer / bundle scripts
    participant A as agent-bin
    participant OS as host filesystem and service manager
    participant SVC as agent service
    participant CP as controld gRPC

    O->>I: run sqlaudit-agent-&lt;id&gt;.run / setup exe / install-windows.ps1
    I->>I: unpack payload to temp dir, restrict agent.conf and client.key
    I->>I: apply KEY=VALUE overrides to agent.conf
    I->>A: agent-bin --config agent.conf --check
    alt check fails
        I-->>O: error, nothing installed
    end
    I->>A: agent-bin install --config agent.conf [--install-dir D] [--skip-check]
    A->>A: require privileges, load config, verify client.crt/.key/ca.crt exist
    A->>A: plan install, ensure the service is ours (never touch a foreign one)
    A->>A: stage files in &lt;dir&gt;.staging, restrict dir, run check on staged conf
    alt staged check fails
        A-->>O: the configuration failed the check; nothing was installed or changed (fix agent.conf or pass --skip-check)
    end
    A->>OS: stop and remove the owned service (if replacing)
    A->>OS: rename staged files into &lt;install dir&gt;
    A->>OS: register and start the service
    OS->>SVC: start
    SVC->>CP: mTLS connect, FetchConfig, Heartbeat
    CP-->>SVC: config, heartbeat ok
```

Notes grounded in the code:

- `agent-bin install` refuses to replace a service it does not own
  (`agent/crates/agent-bin/src/install.rs:ensure_owned`):

  ```text
  service SqlAuditAgent$<suffix> already exists but does not belong to this agent (its binary is `<path>`); refusing to modify it. Nothing was changed
  ```
- `agent-bin uninstall [--quiet] [--keep-data]` stops and removes the service,
  deletes the install directory and keeps buffer/cursor files with
  `--keep-data`; `agent-bin status` prints the service state and the last
  heartbeat line from the log.
- The bundle's `install-windows.ps1`/`install-systemd.sh` and `agent-bin install`
  are two paths to the same layout: one service per instance
  (`SqlAuditAgent$<suffix>` / `sqlaudit-agent-<suffix>.service`) in
  `...\SQL Audit Platform\agent\<suffix>` (`/opt/sql-audit-platform/agent/<suffix>`;
  the scripts run the unit as user `sqlaudit`). Installing or removing one instance
  never touches another instance's service or directory. The bundle also carries
  `uninstall-windows.ps1`/`uninstall-systemd.sh`, scoped to that instance. An older
  shared install (`SqlAuditAgent`, `sqlaudit-agent`, `SqlAuditPlatformAgent`) is
  migrated only when its `agent.conf` has the same `INSTANCE_ID`; see
  [Reinstall or upgrade an agent](../../operations/runbooks/reinstall-an-agent.md#several-instances-on-one-host).
- The ZIP bundle does not carry POSIX modes; the Linux scripts set
  `client.key` and `agent.conf` to 0600, and on Windows the installers restrict
  them to `SYSTEM` and `Administrators` with `icacls`
  (`control-plane/internal/factory/prepare.go:systemdInstallScript`,
  `windowsInstallScript`).

> Inferred: on Windows the setup stub drives the same `agent-bin install` path.
> Only its README text (`installerReadme`) and the payload are visible in this
> repository; the stub itself is a prebuilt executable.

## Heartbeat and renewal

Agent side: `Heartbeat` every 30 s (`HEARTBEAT_INTERVAL`,
`agent/crates/agent-core/src/client.rs:38`) and a renewal check at most every
24–25 h (`renewal_check_delay`).

```mermaid
sequenceDiagram
    autonumber
    participant AG as agent
    participant CP as controld gRPC
    participant CA as ca.CA
    participant S as store

    AG->>CP: Heartbeat{instance_id, agent_version}
    CP->>CP: TLS verify client cert
    CP->>CP: ClientIdentity (CN == sqlaudit://agent/&lt;id&gt;)
    CP->>S: CertificateStatus(serial, identity)
    alt serial revoked, or unknown and identity legacy-revoked
        CP-->>AG: PermissionDenied client certificate revoked
    else unregistered but not revoked
        CP->>CP: log once unregistered certificate
    end
    CP->>CP: checkClaim(identity, instance_id)
    alt mismatch
        CP-->>AG: PermissionDenied instance id does not match client certificate identity
    end
    CP->>S: UpsertAgent(agent, instance, version, now)
    CP-->>AG: HeartbeatResponse

    Note over AG: every 24-25 h, if not_after - now <= 30 days
    AG->>AG: generate new P-256 key and CSR
    AG->>CP: RenewCertificate{csr_pem}
    CP->>CP: identify (certificate required, identity never from the request)
    CP->>CA: IssueClientCertFromCSR(rec, identity, csr)
    CA->>CA: validate CSR signature, P-256 key, CN == identity, extensions
    CA->>S: RecordRenewedClientCert (BEGIN IMMEDIATE)
    alt instance or legacy certificates revoked
        S-->>CA: ErrRenewalRevoked
        CP-->>AG: PermissionDenied certificate renewal denied: identity revoked
    else renewed within 24 h
        S-->>CA: ErrRenewalRateLimited
        CP-->>AG: ResourceExhausted certificate renewal rate limit exceeded; retry later
    else invalid CSR
        CP-->>AG: InvalidArgument invalid certificate request
    end
    S-->>CA: serial recorded
    CA-->>CP: certificate_pem, chain_pem, not_after_unix
    CP-->>AG: RenewCertificateResponse
    AG->>AG: validate response (identity, SAN, public key, not_after)
    AG->>AG: stage and rename client.key, client.crt, ca.crt
```

Failure handling: a renewal timeout (30 s, `RENEWAL_TIMEOUT`), a rejected RPC or
an install failure keeps the old key and certificate and is logged by category
only (`log_renewal_error`, `log_renewal_status`); `Unimplemented` is logged
once. The renewal cursor is per process, so a restart checks again. The agent
renews at 30 days remaining, which is inside the 90-day client lifetime; an
already expired certificate cannot be renewed because the mTLS handshake fails
first. During `ReportEvents` the same revocation check runs again before every
stored batch (`ingest.go:ReportEvents`), so a revocation also stops a stream
that is already open.

## Revoke an agent

`POST /api/instances/{id}/revoke` with `{"reason": "..."}`
(`control-plane/internal/api/factory.go:handleCertificates` →
`control-plane/internal/store/certificates.go:RevokeInstance`).

```mermaid
sequenceDiagram
    autonumber
    actor A as Admin
    participant API as HTTP API
    participant S as store
    participant G as controld gRPC
    participant AG as agent

    A->>API: POST /api/instances/{id}/revoke {"reason": "..."}
    API->>API: authenticate, accessInstances (admin)
    alt method not POST
        API-->>A: 405 method not allowed (Allow: POST)
    else bad content type / body
        API-->>A: 415 / 413 / 400 invalid JSON body
    else empty reason
        API-->>A: 400 reason is required
    else reason over 200 runes
        API-->>A: 400 reason must be at most 200 characters
    end
    API->>S: RevokeInstance(id, reason, now)
    S->>S: BEGIN, check instance exists
    alt unknown instance
        S-->>API: sql.ErrNoRows
        API-->>A: 404 instance not found
    end
    S->>S: set revoked_at, revoked_reason where not revoked
    S->>S: set legacy_revoked_at where NULL
    S->>S: revoke every unrevoked client cert of the identity
    S->>S: COMMIT
    API->>S: GetInstance + ListCertificates(id)
    API-->>A: 200 certificatesResponse (instance revocation + certificate list)

    AG->>G: next RPC or next events batch
    G-->>AG: PermissionDenied client certificate revoked
```

Re-enabling: issuing a new certificate for the instance (bundle, installer or
`issue-agent`) clears `revoked_at`/`revoked_reason` in the same transaction as
the insert (`store.RecordCertificate`), but never `legacy_revoked_at`
(migration 0010). A renewal (`RecordRenewedClientCert`) never clears either:
it refuses a revoked identity. The operational procedure is planned as
`revoke-an-agent.md`.

## Server audit specification groups

The `server-spec` script (and `setup-sql-audit.sql` in the bundle) adds the
audit action groups of the selected categories to the specification
`SqlAuditPlatform_Server`
(`control-plane/internal/factory/prepare.go:categoryGroups`,
`scripts.go:genServerSpec`):

| Category | Groups |
|----------|--------|
| `login` | `SUCCESSFUL_LOGIN_GROUP`, `FAILED_LOGIN_GROUP` |
| `permission` | `SERVER_PERMISSION_CHANGE_GROUP`, `DATABASE_PERMISSION_CHANGE_GROUP`, `SERVER_ROLE_MEMBER_CHANGE_GROUP`, `DATABASE_ROLE_MEMBER_CHANGE_GROUP`, `SERVER_PRINCIPAL_CHANGE_GROUP`, `DATABASE_PRINCIPAL_CHANGE_GROUP`, `LOGIN_CHANGE_PASSWORD_GROUP`, `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP`, `SERVER_OBJECT_OWNERSHIP_CHANGE_GROUP`, `DATABASE_OWNERSHIP_CHANGE_GROUP`, `DATABASE_OBJECT_OWNERSHIP_CHANGE_GROUP`, `SCHEMA_OBJECT_OWNERSHIP_CHANGE_GROUP`, `SERVER_PRINCIPAL_IMPERSONATION_GROUP`, `DATABASE_PRINCIPAL_IMPERSONATION_GROUP` |
| `ddl` | `DATABASE_OBJECT_CHANGE_GROUP`, `SCHEMA_OBJECT_CHANGE_GROUP`, `DATABASE_CHANGE_GROUP`, `SENSITIVITY_CLASSIFICATION_CHANGE_GROUP` (SQL Server 2019+ only) |
| `dml` | `SCHEMA_OBJECT_ACCESS_GROUP` |
| `admin` | `BACKUP_RESTORE_GROUP`, `SERVER_STATE_CHANGE_GROUP`, `SERVER_OPERATION_GROUP`, `AUDIT_CHANGE_GROUP`, `TRACE_CHANGE_GROUP`, `DBCC_GROUP`, `SERVER_OBJECT_CHANGE_GROUP`, `USER_DEFINED_AUDIT_GROUP` |

- `SENSITIVITY_CLASSIFICATION_CHANGE_GROUP` only exists from SQL Server 2019
  (major version 15). It is never in the static `CREATE`/`ADD` lists: a
  separate batch ("Section 1b") checks `SERVERPROPERTY('ProductVersion')` at
  runtime and adds it through dynamic SQL, so the same script runs on every
  version and older servers print a "skipped" message.
- The script is re-runnable over an existing specification. It never drops
  the server specification or the server audit: it adds only the missing groups,
  switching the specification `OFF` for the change and back `ON` afterwards
  (also when an `ADD` fails). A cancelled batch can leave it off; see the
  [upgrade note](../../operations/release.md#password-changes-and-unlocks-login_change_password_group).
- The master xp_cmdshell section (also in `setup-sql-audit.sql`) handles a
  stale `SqlAuditPlatform_DB` bound to a NULL or previous audit: it is switched
  `WITH (STATE = OFF)` when enabled, dropped and recreated for the current
  audit, not rejected with 50005. A missing server audit still raises THROW
  50001/50004; `setup-sql-audit.sql` contains only that guarded `DROP DATABASE
  AUDIT SPECIFICATION`.
- **Existing installations are not changed automatically.** After upgrading,
  the operator must regenerate the `server-spec` script (or
  `setup-sql-audit.sql`) and run it on each SQL Server to get the new groups.
  The `verify` script lists the groups configured in the specification, plus
  the server major version and whether the sensitivity group is supported.

## Server audit WHERE (owned by the operator)

The `server-audit` script (`GET /api/instances/{id}/scripts/server-audit`, the
agent bundle's `setup-sql-audit.sql`, and the factory register/prepare paths)
never writes, replaces or removes the SQL Server audit `WHERE` predicate. It
no longer reads or validates the Noise exclusions, and the per-request
`exclude_principals` option that fed the predicate is gone: exclusion rules are
applied only by the agent in its query, within ~60 s of a change, without
re-running any script.

- A new audit is created without a `WHERE`.
- An existing audit's predicate is left untouched on every run, including a
  hand-made predicate with many `NOT LIKE` clauses. The script does not toggle
  the audit `OFF`/`ON` to change it.
- When an existing predicate is present, the script prints its value and points
to the comments at the top, which show how to restore the operator's own
filter. Exact T-SQL in the script comments:

  ```sql
  SELECT predicate FROM sys.server_audits WHERE name = N'SqlAuditPlatform';
  ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = OFF);
  ALTER SERVER AUDIT [SqlAuditPlatform] WHERE <su filtro>;
  -- or, to remove any filter:
  ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE;
  ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = ON);
  ```

- **Migration from versions up to 0.1.45:** if their `server-audit` script wrote
exclusion clauses into the audit filter, the new script leaves that filter as
is. Set it back to the operator's own with the statements above, or leave it:
the agent applies every exclusion anyway.
- The API keeps the additive boolean `server_side` on every rule in its JSON
for compatibility, always `false`.
- **Disk:** excluded events are still written by SQL Server to the `.sqlaudit`
files and use the same disk space and rollover; only the agent stops reading
them into the platform.
- The `agent-permissions` script also grants `VIEW SERVER STATE` (audit
  runtime status and disk free space for health) unless already granted or
  implied by `CONTROL SERVER`.

## SQL Server on Linux

- `audit_path` accepts POSIX patterns such as `/var/opt/mssql/audit/*.sqlaudit`
  (`validateInput` only requires a `*` or a `.sqlaudit` suffix). The `server-audit`
  script derives the folder from the path (`/var/opt/mssql/audit/`) and joins it with `/`.
- With no `audit_path` and no `audit_dir`, the factory does not know the OS of the
  SQL Server when it generates the script, so the script declares `@audit_dir` and
  chooses at run time: `/var/opt/mssql/audit/` when `@@VERSION` contains
  `on Linux`, `D:\SqlAudit\` otherwise, and creates the audit with dynamic SQL
  (`CREATE SERVER AUDIT` needs a literal path). The `setup-sql-audit.sql` of the
  install bundle keeps the `$(AUDIT_DIR)` sqlcmd variable instead.
- Permissions: the folder must exist and be owned by the `mssql` user
  (`sudo mkdir -p /var/opt/mssql/audit && sudo chown mssql:mssql /var/opt/mssql/audit`).
  Details and the health disk lookup: [SQL Server on Linux](../../operations/sql-server-on-linux.md).
