---
title: System context (C4 level 1)
owner: TBD
sources:
  - README.md
  - proto/audit/v1/audit.proto
  - control-plane/cmd/controld/*.go
  - control-plane/internal/ingest/*.go
  - control-plane/internal/api/*.go
  - control-plane/internal/auth/*.go
  - agent/crates/agent-core/src/*.rs
  - agent/crates/agent-bin/src/*.rs
  - desktop/src/*.rs
  - web/src/**
  - docs/images/c4-context.svg
verified: db5df24
status: current
---

# System context

SQL Audit Platform is a centralized SQL auditing system for SQL Server fleets. A Rust
agent on each database server reads the engine's audit records, normalizes them into the
canonical `audit_event` contract and reports them over mTLS gRPC; the Go control plane
(`controld`) stores them, serves global, per-instance and per-database views, evaluates alarm
rules and can email notifications. v1 targets SQL Server: the contract reserves other
engines in the `Engine` enum (`proto/audit/v1/audit.proto`), but the shipped source is SQL
Server (`SqlServerSource` in `agent/crates/agent-core/src/sqlserver.rs`, per `README.md`).

![System context (C4 level 1)](../images/c4-context.svg)

Figure — System context (C4 level 1).

```mermaid
flowchart LR
    dba(["DBA"])
    auditor(["Auditor"])
    admin(["Security / compliance admin"])
    agentop(["Agent operator"])

    sql["SQL Server instances<br/>(external)"]
    platform["<b>SQL Audit Platform</b><br/>Ingest, store, rules, API, factory, CA"]
    smtp["SMTP server<br/>(external)"]
    ldap["AD / LDAP directory<br/>(external)"]
    browser["Operator browser<br/>Web SPA"]
    console["Desktop console<br/>GPUI"]

    dba -->|"Configures auditing"| sql
    dba -->|"Reads audit views"| browser
    auditor -->|"Reads audit views (viewer)"| browser
    admin -->|"Rules, settings, certificates"| browser
    agentop -->|"Prepares, installs, revokes agents"| console
    browser -->|"HTTP(S) /api"| platform
    console -->|"HTTP(S) /api (loopback default)"| platform
    sql -->|"Audit records and inventory<br/>(via the agent)"| platform
    platform -->|"Alarm email"| smtp
    platform -->|"Login bind / search"| ldap
```

| Actor or system | Type | Role | Exchange with the platform | Evidence |
|---|---|---|---|---|
| DBA | Person | Owns the SQL Server instances and the host running the agent; reads events and manages instances | Configures SQL Server auditing directly; uses the web UI or desktop console over `/api` | `agent/crates/agent-core/src/sqlserver.rs` reads the audit files; `control-plane/internal/api/handler.go:187` `routes` |
| Auditor | Person | Reads the audit log, filters, labels and per-database views | Viewer role: `GET` on read routes, `403` on admin routes | `control-plane/internal/api/auth.go:49` `accessReadOnly`; `control-plane/internal/auth/auth.go:19` `RoleViewer` |
| Security / compliance admin | Person | Owns alarm rules, exclusions, retention, SMTP/LDAP settings and certificate revocation | Admin role on sensitive routes | `control-plane/internal/api/handler.go:187` (`/api/backup`, `/api/settings/*`, `accessAdmin`); `control-plane/internal/auth/auth.go:18` `RoleAdmin` |
| Agent operator | Person | Provisions, installs, renews and revokes agents on database servers | Downloads agent bundles/installers, runs `controld issue-agent`, runs the setup executables | `control-plane/internal/api/factory.go:220`; `control-plane/cmd/controld/main.go` `issueAgent` |
| SQL Server instances | External software system | Produce audit records and table/column inventory | Read-only by the agent: audit files plus `sys.tables`, `sys.schemas`, `sys.columns` and `sys.sensitivity_classifications` | `agent/crates/agent-core/src/sqlserver.rs`; `agent/crates/agent-core/src/sqlserver_inventory.rs` |
| SQL Audit platform | System in scope | Central ingest, storage, views, alarms and agent provisioning | gRPC to agents, HTTP to clients, SMTP, LDAP | `control-plane/cmd/controld/main.go` `run`; `proto/audit/v1/audit.proto` `AuditService` |
| SMTP server | External software system | Delivers alarm email | SMTP with a configurable TLS mode | `control-plane/cmd/controld/main.go` `rules.NewLiveEmailNotifier`; `control-plane/internal/config/config.go:211` |
| AD / LDAP directory | External software system | Authenticates operators and resolves group membership | LDAP(S) or StartTLS bind and search, 10 s timeout | `control-plane/internal/auth/ldap.go:19` `ldapTimeout`; `control-plane/internal/api/login.go` |
| Operator browser | External client | Runs the embedded single-page app | HTTP(S) `/` for assets, `/api` for JSON | `control-plane/internal/api/handler.go:23` `//go:embed static`; `web/src/App.svelte` |
| Desktop console | External client | Native GPUI console | HTTP(S) `/api`, loopback by default | `desktop/src/api.rs:16` `DEFAULT_API_BASE` |

Both clients are front ends over the same JSON API (`web/src/lib/api.js`,
`desktop/src/api.rs`); neither embeds the control plane.

## Open questions

- Who owns the platform and these documents? The front matter says `owner: TBD` because the
  repository names no owner or maintainer.
- Which team owns the SMTP and LDAP integrations? The code owns the settings
  (`control-plane/internal/api/settings.go`) but no team is recorded.
- Is the desktop console the primary operator surface or a companion to the web UI? Both call
  the same API (`desktop/src/api.rs`, `web/src/lib/api.js`) and no decision record names the
  audience split.
