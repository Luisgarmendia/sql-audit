---
title: Instances and certificates
owner: TBD
sources:
  - control-plane/internal/factory/**
  - control-plane/internal/ca/**
  - control-plane/internal/store/instances.go
  - control-plane/internal/store/agents.go
  - control-plane/internal/store/certificates.go
  - control-plane/internal/store/renewal.go
  - control-plane/internal/api/factory.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/ingest/renewal.go
  - control-plane/internal/ingest/tls.go
  - control-plane/cmd/controld/main.go
  - agent/crates/agent-bin/src/install.rs
  - agent/crates/agent-bin/src/plan.rs
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/renewal.rs
verified: e66b5fc
status: current
---

# Instances and certificates

The agent factory and the internal certificate authority: an admin registers a
SQL Server instance, the control plane mints and records the agent's mTLS
client certificate, and hands out a ready-to-install agent bundle, installer or
generated T-SQL. Afterwards the agent authenticates with that certificate, keeps
it renewed, and an admin can revoke it.

## What it does

- **Registers** a SQL Server instance (`POST /api/instances` →
  `factory.Register`): validates the id, name, host, port, categories, audit
  path and SQL authentication, seals the SQL password with the master key and
  stores the row (`control-plane/internal/factory/register.go:Register`).
- **Several instances on one host**: each registered instance is an independent
  agent install with its own service, directory, buffer, cursor and certificate, so
  `HOST\INST1` and `HOST\INST2` (and the default instance) run side by side. The
  service name is `SqlAuditAgent$<suffix>` on Windows and the unit is
  `sqlaudit-agent-<suffix>.service` on Linux; `<suffix>` is derived from the
  instance id by `factory.ServiceSuffix` (Rust twin:
  `agent/crates/agent-bin/src/instance_suffix.rs`) and the install directory is
  `...\SQL Audit Platform\agent\<suffix>` (`/opt/sql-audit-platform/agent/<suffix>`).
  See [Reinstall or upgrade an agent](../../operations/runbooks/reinstall-an-agent.md#several-instances-on-one-host).
- **Named instances**: the instance form takes the `host` as `HOST` or
  `HOST\INSTANCE`. The agent does not use the SQL Browser (UDP 1434), so a named
  instance must also have its **explicit TCP port** (the `port` field); the generated
  `agent.conf` then carries `SQL_HOST=HOST\INSTANCE` and `SQL_PORT=<port>`, and the
  agent connects to `HOST:<port>`. Without a port a named-instance `agent.conf` leaves
  `SQL_PORT` empty with a note and the agent refuses to start until it is set
  (`agent/crates/agent-bin/src/config.rs:build_sql`,
  `control-plane/internal/factory/prepare.go:agentConf`). The console form hint for the
  host field is not yet updated to mention this.
- **Updates** it partially (`PATCH /api/instances/{id}` → `factory.Update`):
  nil fields keep their stored value, switching `sql_auth` to `windows` clears
  the SQL username and the stored ciphertext
  (`control-plane/internal/factory/register.go:Update`).
- **Issues** the agent's client certificate with identity = instance id, valid
  90 days, and records it in the certificate registry before returning it
  (`control-plane/internal/ca/ca.go:IssueClientCert`, `signAndRecord`).
- **Packs** the credentials and settings into a ZIP bundle
  (`GET /api/instances/{id}/agent-bundle`) or a self-contained per-OS
  installer (`GET /api/instances/{id}/agent-installer`)
  (`control-plane/internal/factory/prepare.go:PrepareAgent`,
  `control-plane/internal/factory/installer.go:PrepareInstaller`). Both
  consoles offer the bundle and installer downloads.
- **Generates** T-SQL for SQL Server audit setup, permissions, verification
  and rollback (`GET /api/instances/{id}/scripts[/{name}]` →
  `factory.GenerateScript`, `control-plane/internal/factory/scripts.go`).
  `server-spec` for the `permission` category includes
  `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP` (table GRANT/REVOKE/DENY) alongside
  `LOGIN_CHANGE_PASSWORD_GROUP`; older installations show
  `audit_script_outdated` until it is re-applied.
- **Authenticates** agents by certificate on the gRPC listener, checks the
  registry for revocation on every RPC and every stored batch, and renews
  certificates from a CSR (`control-plane/internal/ingest/tls.go:identifyCert`,
  `checkCert`; `control-plane/internal/ingest/renewal.go:RenewCertificate`).
- **Revokes** an instance's agent certificates (`POST
  /api/instances/{id}/revoke` → `store.RevokeInstance`) and lists them
  (`GET /api/instances/{id}/certificates` → `store.ListCertificates`).
- **Maintains** the gRPC server certificate: issued on first run, reissued when
  it expires within 30 days, its SANs no longer match the configured hosts, or
  it was not issued by the current CA (`control-plane/internal/ca/servercerts.go:ensureServerCert`).

Who uses it:

| Person | Does |
|---|---|
| Admin operator (role `admin`, or the break-glass admin token) | Registers and edits instances, downloads bundles/installers, generates scripts, revokes certificates |
| Viewer (role `viewer`) | Reads instance metadata and the script catalogue only |
| Agent operator (on the SQL Server host) | Runs the installer or the generated scripts, holds the bundle files |
| The agent itself | Connects with the issued certificate, heartbeats, renews it |

## Components (C4 level 3)

```mermaid
flowchart TB
    subgraph browser["Operator clients"]
        ui["Web SPA / desktop console"]
        cli["controld issue-agent CLI"]
    end
    subgraph api["HTTP API container (controld)"]
        authz["authenticate + route policy<br/>auth.go"]
        hInst["handleInstances / handleInstanceSub<br/>factory.go"]
        hCert["handleCertificates<br/>factory.go"]
        hDl["serveInstaller / agent-bundle<br/>factory.go"]
        hScript["handleScripts<br/>factory.go"]
    end
    subgraph factory["factory package"]
        reg["Register / Update"]
        mat["prepareMaterial"]
        bundle["PrepareAgent / PrepareInstaller"]
        scripts["GenerateScript"]
    end
    subgraph ca["ca package"]
        issue["CA issue functions<br/>IssueClientCert / IssueClientCertFromCSR / IssueServerCert"]
        files["CA.WriteAgentFiles"]
        srv["ServerCerts"]
    end
    subgraph store["store package (SQLite)"]
        tInst[("instances")]
        tAg[("agents")]
        tCert[("issued_certificates")]
    end
    subgraph grpc["gRPC ingest container"]
        hb["Heartbeat"]
        ren["RenewCertificate"]
        chk["identifyCert / checkCert"]
    end
    agent["Agent<br/>agent-bin"]
    sql["SQL Server instance<br/>(audit files)"]

    ui --> authz --> hInst & hCert & hDl & hScript
    cli --> files
    hInst --> reg
    hDl --> bundle
    hScript --> scripts
    hCert --> tCert
    bundle --> mat --> issue
    issue --> tCert
    files --> issue
    files --> tCert
    reg --> tInst
    srv --> issue
    agent -->|"mTLS gRPC"| chk --> tCert
    hb --> tAg
    ren --> issue
    agent -->|"reads audit files"| sql
```

| Component | Responsibility | Code |
|---|---|---|
| `authenticate` + route policies | Token check and per-route role policy for every `/api` request | `control-plane/internal/api/auth.go:authenticate`, `accessInstances` |
| Instance handlers | Create, list, get, patch instances; dispatch sub-paths | `control-plane/internal/api/factory.go:handleCreateInstance`, `handleUpdateInstance`, `handleGetInstance`, `handleInstanceSub` |
| Certificate handlers | Revoke and list an instance's certificates | `control-plane/internal/api/factory.go:handleCertificates` |
| Download handlers | Stream the ZIP bundle or the per-OS installer | `control-plane/internal/api/factory.go:handleInstanceSub` (bundle), `serveInstaller` |
| Script handler | Script catalogue and generated T-SQL | `control-plane/internal/api/factory.go:handleScripts` |
| Registration | Validate, seal the SQL password, insert or merge the instance | `control-plane/internal/factory/register.go:Register`, `Update` |
| Bundle material | Mint the certificate, render `agent.conf`, embed installer scripts | `control-plane/internal/factory/prepare.go:prepareMaterial`, `PrepareAgent` |
| Installer | Windows stub + ZIP + trailer, or Linux self-extracting `.run` | `control-plane/internal/factory/installer.go:PrepareInstaller` |
| CA | Mint and record certificates, write agent files, keep the server certificate current | `control-plane/internal/ca/ca.go:IssueClientCert`, `IssueClientCertFromCSR`, `WriteAgentFiles`; `servercerts.go:ServerCerts` |
| Certificate registry | Record serials, clear instance revocation on re-issue, look up status | `control-plane/internal/store/certificates.go:RecordCertificate`, `CertificateStatus`, `RevokeInstance`, `ListCertificates` |
| Agent liveness | Upsert or touch the agent row on heartbeat and accepted events | `control-plane/internal/store/agents.go:UpsertAgent`, `TouchAgent` |

## Depends on / used by

- **Uses:** the `store` package for `instances`, `agents` and
  `issued_certificates`; the master key (`config.MasterKey`) for the SQL
  password and the CA key; the filesystem for the CA directory, the server
  certificate and the agent binaries (`--agent-binary-dir`).
- **Used by:** the agent (certificate identity, renewal), the gRPC ingest
  service (revocation), the web UI and desktop console (instance and
  certificate screens), and the T-SQL scripts an operator runs on SQL Server.

External dependencies: a SQL Server instance (the agent reads its audit
files), the configured agent binary directory holding `agent-bin`,
`agent-bin.exe` and the Windows setup stub `sqlaudit-agent-setup.exe`, and the
data directory holding the CA (`ca.crt`, `ca.key.enc`) and server certificate.
The factory and the CA need no network service: no SMTP, no LDAP and no
external CA is involved in issuing (LDAP only matters for operator login, see
[authentication](../../security/auth.md)).

## Access policy

Routes are registered once (`control-plane/internal/api/handler.go:195-196`)
and every route carries a policy. The full policy model is in
[the HTTP API](../../api/http.md); for this feature:

| Route | Policy | Viewer |
|---|---|---|
| `GET /api/instances` | `accessReadOnly` | allowed |
| `POST /api/instances` | `accessReadOnly` (non-GET is admin) | denied |
| `GET /api/instances/{id}` | `accessInstances` | allowed |
| `PATCH /api/instances/{id}` | `accessInstances` | denied |
| `GET /api/instances/{id}/scripts` | `accessInstances` | allowed |
| `GET /api/instances/{id}/scripts/{name}` | `accessInstances` | denied |
| `GET /api/instances/{id}/agent-bundle` | `accessInstances` | denied |
| `GET /api/instances/{id}/agent-installer` | `accessInstances` | denied |
| `GET /api/instances/{id}/certificates` | `accessInstances` | denied |
| `POST /api/instances/{id}/revoke` | `accessInstances` | denied |

`accessInstances` lets a viewer through only for a `GET` whose sub-path is
empty or exactly `scripts` (`control-plane/internal/api/auth.go:53-61`). The
agent-facing gRPC listener is not covered by these roles: access there is the
client certificate itself (see [authentication](../../security/auth.md)).

## Files

- [Data](data.md): `InstanceRecord`, `Agent`, `IssuedCert` and the
  `instances`, `agents`, `issued_certificates` tables.
- [States](states.md): agent, client certificate, server certificate and
  instance-revocation lifecycles.
- [Flows](flows.md): register, issue, install, heartbeat/renew, revoke.

## Open questions

- Is `agents.cert_serial` (migration 0001) meant to track the agent's current
  certificate serial? No code writes it; the registry keyed by identity is what
  is used instead. `TBD (owner: control-plane maintainer)`.
- Resolved: the bundle scripts and `agent-bin install` now use the same per-instance
  names (`SqlAuditAgent$<suffix>` / `sqlaudit-agent-<suffix>`) and directories; the
  old shared `SqlAuditAgent`/`sqlaudit-agent` and `SqlAuditPlatformAgent` installs
  are upgraded in place when they belong to the same instance id.
- The console instance form (`desktop/src/app.rs`) does not yet tell the user that a
  `HOST\INSTANCE` host needs an explicit port. `TBD (owner: desktop maintainer)`.
