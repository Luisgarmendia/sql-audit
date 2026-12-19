---
title: Documentation map
owner: TBD
sources:
  - docs/architecture/**
  - docs/adr/**
  - docs/security/**
  - docs/operations/**
  - docs/api/**
  - docs/features/**
verified: 36208cc
status: current
---

# SQL Audit Platform - documentation

SQL Audit Platform is centralized SQL auditing for SQL Server fleets: a Rust agent on each
database server reads the engine's audit records, normalizes them into the canonical
`audit_event` contract and reports them over mTLS gRPC, and the Go control plane (`controld`)
stores them in embedded SQLite, serves the HTTP API and web UI, evaluates alarm rules and
provisions agents through its factory and internal certificate authority.

## Start here

- Run it on one machine: [Local setup](operations/local-setup.md).
- Understand it in order: [System context](architecture/c4-context.md) -> [Containers](architecture/c4-containers.md) -> [Features](#features).
- Vocabulary: [Glossary](glossary.md).

## Architecture

`architecture/` describes the system as a whole: who it serves, what it is made of, where it
runs and the limits it guarantees.

- [System context (C4 level 1)](architecture/c4-context.md) - the people, SQL Server instances, SMTP server, AD/LDAP directory, web SPA and desktop console around the platform.
- [Containers (C4 level 2)](architecture/c4-containers.md) - what it is made of: the `controld` daemon with embedded SQLite and web SPA, the Rust agent, the desktop console, the proto contract and the host installer.
- [Deployment](architecture/deployment.md) - where each piece runs: addresses and TLS, the host installer, Windows service lifecycle, agent deployment, upgrade and rollback.
- [Non-functional requirements](architecture/nfr.md) - the limits, defaults and timeouts the code or configuration fixes, and what is not established.

## Decisions (ADRs)

`adr/` records the platform decisions, seeded from the A-series decisions in
`odd/tasks/sql-audit-platform.md`.

| ADR | Decision |
|---|---|
| [0001 - Agent/center split](adr/0001-agent-center-split.md) | The agent only collects, buffers and reports; correlation, rules and alarms live in the control plane. |
| [0002 - Language split](adr/0002-language-split.md) | Rust for the agent, Go for the control plane, one native installer per OS (superseded in part: the web UI is served by the headless core). |
| [0003 - gRPC with mutual TLS](adr/0003-grpc-mutual-tls.md) | Agents reach the platform over gRPC with mTLS and are authenticated by certificate identity. |
| [0004 - Embedded SQLite storage](adr/0004-embedded-sqlite-storage.md) | Embedded `modernc.org/sqlite` (pure Go, cgo-free) is the default store, so no external database is required. |
| [0005 - Multi-engine Source abstraction](adr/0005-multi-engine-source-abstraction.md) | Every engine normalizes into the same canonical event through the agent's `Source` trait; new engines are additive. |
| [0006 - Canonical event model](adr/0006-canonical-event-model.md) | The event contract is defined once (proto + SQL schema) and every other component depends on it. |
| [0007 - Self-contained control plane](adr/0007-self-contained-control-plane.md) | One control plane embeds storage, ingest, rules, UI, agent factory and internal CA, and runs as a desktop app and as a headless server daemon. |
| [0008 - Encrypted transport: mTLS over TCP](adr/0008-encrypted-transport-mtls-tcp.md) | mTLS over TCP (gRPC/HTTP2) on one port is the v1 channel; QUIC is deferred and plain UDP is rejected. |
| [0009 - Internal certificate authority](adr/0009-internal-certificate-authority.md) | The internal CA mints one client certificate per agent and holds the root, so operators never handle certificates by hand. |

## Security

`security/` covers who can reach the platform and what it protects.

- [Authentication and authorization](security/auth.md) - the two trust domains: operator authentication (admin token, AD/LDAP login, sessions, throttling, roles and route policy) and agent identity over gRPC mTLS.
- [Data classification](security/data-classification.md) - what the platform holds and how sensitive it is: SQL statement text in events, credentials, the master key, certificates and backups, and where statement text travels.
- [Threat model](security/threat-model.md) - assets, trust boundaries and entry points, STRIDE per boundary, the controls actually present, and the mitigations that are unproven or missing.

## Operations

`operations/` is how to run, configure, deploy and repair the platform.

- [Local setup](operations/local-setup.md) - from a fresh clone to a running control plane, web UI, desktop console and agent on one machine: prerequisites, Make targets, first build, foreground run and agent configuration.
- [Deploy and rollback](operations/deploy-and-rollback.md) - the procedure: build the host installer, install or upgrade, service install/status/uninstall, install an agent, roll back and verify.
- [Configuration](operations/config.md) - every configuration input grouped by the program that reads it (`controld` flags and environment variables, `agent.conf` keys, desktop console and web UI settings), each with its reading code and default.
- [Error surfaces](operations/errors.md) - where the platform produces errors and what it emits there: HTTP API, control-plane startup and migrations, agent runtime and logs, service control.
- [Update troubleshooting](operations/update-troubleshooting.md) - manual fixes for host and agent updates: the agent update loop, a partial host upgrade, a stale agent target, an agent that does not stage, and a host that does not see a new release.

### Runbooks

- [Back up and restore the control plane](operations/runbooks/backup-and-restore.md) - take, verify and restore a passphrase-encrypted `.sqlbackup` archive, with the known failure modes.
- [Revoke an agent](operations/runbooks/revoke-an-agent.md) - revoke an agent's identity and certificates, what revocation does, how to verify it and how to roll back.
- [Reinstall or upgrade an agent](operations/runbooks/reinstall-an-agent.md) - reinstall or upgrade the agent service on a database server, verify it, and escape a failed run.

## API

`api/` documents the two interfaces the platform exposes.

- [gRPC audit API](api/grpc-audit.md) - the `audit.v1.AuditService` contract from `proto/audit/v1/audit.proto`: service, methods, messages, enums, buf layout and compatibility rules.
- [Control-plane HTTP API](api/http.md) - the JSON API under `/api/` and the embedded web UI: access model, routes by area, UI mount and compatibility notes.

## Features

Each feature document owns its entities, states and flows; other documents link to it
instead of repeating it. Every feature has a `README.md`, and most add `data.md` (tables and
wire entities), `flows.md` and `states.md` (lifecycles).

### Audit ingestion

- [Audit ingestion](features/audit-ingestion/README.md) - the path from a SQL Server Audit record to a stored row: what the agent collects, normalizes, buffers and reports, and what `controld` ingests.
- [Audit ingestion - data model](features/audit-ingestion/data.md) - `AuditEvent`, inventory messages, `AuditConfig` and `ExclusionRule`, on-disk records and retention.
- [Audit ingestion - flows](features/audit-ingestion/flows.md) - normal event report, offline buffering and backpressure, replay after a crash, inventory report and certificate renewal.
- [Audit ingestion - states](features/audit-ingestion/states.md) - the agent connection, event buffer and agent certificate lifecycles.

### Audit log

- [Audit log](features/audit-log/README.md) - the read side of the audit trail: listing, search, filters, pagination, event detail and per-instance or per-database drill-down.
- [Audit log - data model](features/audit-log/data.md) - `audit_events`, the read models built on it, and `exclusion_rules`.
- [Audit log - flows](features/audit-log/flows.md) - query with filters and pagination, event detail, drill-down, and how exclusion rules change what is stored or shown.

### Alarms

- [Alarms](features/alarms/README.md) - operator-defined rules evaluated over stored audit events, threshold breaches turned into incidents per rule and group, and notifications.
- [Alarms - data model](features/alarms/data.md) - `alarm_rules` and `alarm_incidents`, the alarm filter and the SMTP settings.
- [Alarms - flows](features/alarms/flows.md) - periodic evaluation, incident open and close, SMTP notification and alarm filter application.
- [Alarms - states](features/alarms/states.md) - the incident lifecycle and the stored status it moves through.

### Instances and certificates

- [Instances and certificates](features/instances-and-certificates/README.md) - the agent factory and internal CA: registering a SQL Server instance, minting and recording agent credentials, installing the agent and revoking it.
- [Instances and certificates - data model](features/instances-and-certificates/data.md) - the instance, agent and certificate tables, plus secrets and their classification.
- [Instances and certificates - flows](features/instances-and-certificates/flows.md) - register an instance, issue credentials (bundle or installer), install the agent, heartbeat and renewal, revoke an agent.
- [Instances and certificates - states](features/instances-and-certificates/states.md) - the agent, issued client certificate, instance revocation and gRPC server certificate lifecycles.

### Access control

- [Access control](features/access-control/README.md) - how an operator is let in: AD/LDAP login that becomes a session, the permanent admin token, and the roles that gate routes.
- [Access control - data model](features/access-control/data.md) - `auth_sessions`, the `ldap.` directory settings, the role and policy model, and retention.
- [Access control - flows](features/access-control/flows.md) - LDAP login, admin-token request, session validation on a route, logout, throttling and lockout.
- [Access control - states](features/access-control/states.md) - the `auth_sessions` row lifecycle.

### Inventory tracking

- [Inventory tracking](features/inventory-tracking/README.md) - the SQL Server catalog picture kept per agent instance and the operator workflow on it: browse databases, follow tables, generate scripts.
- [Inventory tracking - data model](features/inventory-tracking/data.md) - `inventory_tables`, `inventory_columns` and `followed_tables`, their read models, derived fields and consistency rules.
- [Inventory tracking - flows](features/inventory-tracking/flows.md) - inventory stream, ingest and store, browsing in the API and UI, following a table and generating the table audit script.
- [Inventory tracking - states](features/inventory-tracking/states.md) - followed table coverage, the inventory snapshot and the recomputed status.

### Storage and retention

- [Storage and retention](features/storage-and-retention/README.md) - the control plane's embedded SQLite database and its lifecycle: migrations, settings, storage statistics, pruning, backup and restore.
- [Storage and retention - data model](features/storage-and-retention/data.md) - the canonical overview of the database: every table and how it relates, the schema migrations, `settings`, indexes, physical layout and retention.
- [Storage and retention - flows](features/storage-and-retention/flows.md) - startup and migration, retention pruning, encrypted backup and restore, with their failure paths.

## Glossary

- [Glossary](glossary.md) - the domain terms used by the documentation and the code, grouped by first letter, each with its meaning, what it is not to be confused with, the owning document and the code that declares it.

## Legacy documents

These two predate the tree above. They are kept as written and are not normative where a
document in `architecture/`, `security/`, `operations/`, `api/` or `features/` disagrees
with them.

- [Architecture (original)](architecture.md) - the original architecture notes, including the Spanish proposal diagram; partly stale (it still describes the control plane as a Wails desktop app).
- [Engineering standards](engineering-standards.md) - the normative engineering standards: MUST/MUST NOT rules for repo layout, Go, Rust, proto, the canonical event model, storage, security, testing, observability and delivery.

## Keeping this current

Every document carries front matter with `sources` (the code or documents it describes) and
`verified` (the commit it was last checked at). When a source changes, the document is stale:
re-read the source, update the document and bump `verified`. Relative links, front matter,
Mermaid blocks and stale `verified` hashes are checked by the architecture-docs skill's
`docs-check` script, run from the repository root.
