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
verified: f37c951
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

- [Authentication and authorization](security/auth.md) - the two trust domains: operator authentication (admin token, scoped API tokens, AD/LDAP login and sessions with admin listing/revocation, TOTP MFA for directory logins, admin action audit trail, throttling, roles and route policy) and agent identity over gRPC mTLS.
- [Data classification](security/data-classification.md) - what the platform holds and how sensitive it is: SQL statement text in events, credentials, the master key, certificates and backups, and where statement text travels.
- [Threat model](security/threat-model.md) - assets, trust boundaries and entry points, STRIDE per boundary, the controls actually present, and the mitigations that are unproven or missing.

## Operations

`operations/` is how to run, configure, deploy and repair the platform.

- [Local setup](operations/local-setup.md) - from a fresh clone to a running control plane, web UI, desktop console and agent on one machine: prerequisites, Make targets, first build, foreground run and agent configuration.
- [Release procedure](operations/release.md) - tag-driven releases: the nine assets and update descriptor, changelog notes, signing, CI checks and the host update flow.
- [Deploy and rollback](operations/deploy-and-rollback.md) - the procedure: build the host installer, install or upgrade, service install/status/uninstall, install an agent, roll back and verify.
- [Remote deployment](operations/remote-deployment.md) - end-to-end runbook for a Windows control-plane server (`server`/`full` roles, portal HTTPS/DNS/TLS/firewall), agents from the console, `client` workstations with URL/CA, LDAP/MFA login and upgrade/uninstall by role.
- [controld on Linux](operations/controld-on-linux.md) - install the control plane as a hardened systemd service, HTTPS and reverse proxy, upgrades and uninstall.
- [SQL Audit agent on Linux](operations/agent-on-linux.md) - install the agent as a hardened systemd service, SQL login handling, upgrades and self-update.
- [Agent console and automation subcommands](operations/agent-console.md) - `sqlaudit-agent console` terminal UI and non-interactive subcommands on Windows and Linux.
- [TUI panel (`sqlaudit-tui`)](operations/tui-panel.md) - read-only keyboard terminal client for servers reached over SSH or Windows Server Core.
- [SQL Server on Linux](operations/sql-server-on-linux.md) - how the agent detects a Linux SQL Server host, builds POSIX audit paths and handles permissions and free disk.
- [Remote agent actions](operations/remote-agent-actions.md) - restart an agent or request an inventory read from the console, with service-manager checks, order states and manual fallbacks.
- [Audit integrity](operations/audit-integrity.md) - sealing, verification, off-site seal export, reconciliation and coverage/degraded-exclusion readings.
- [Signed evidence packages and scheduled reports](operations/evidence-package.md) - signed evidence ZIP export and offline verification, verification-key publication, scheduled reports and maintenance windows in the web and desktop consoles.
- [Configuration](operations/config.md) - every configuration input grouped by the program that reads it (`controld` flags and environment variables, `agent.conf` keys, desktop console and web UI settings), each with its reading code and default.
- [Error surfaces](operations/errors.md) - where the platform produces errors and what it emits there: HTTP API, control-plane startup and migrations, agent runtime and logs, service control.
- [Update troubleshooting](operations/update-troubleshooting.md) - manual fixes for host and agent updates: the agent update loop, a partial host upgrade, a stale agent target, an agent that does not stage, and a host that does not see a new release.

### Runbooks

- [Back up and restore the control plane](operations/runbooks/backup-and-restore.md) - schedule, take, verify and restore a passphrase-encrypted `.sqlbackup` archive, with the known failure modes.
- [Revoke an agent](operations/runbooks/revoke-an-agent.md) - revoke an agent's identity and certificates, what revocation does, how to verify it and how to roll back.
- [Reinstall or upgrade an agent](operations/runbooks/reinstall-an-agent.md) - reinstall or upgrade the agent service on a database server, verify it, and escape a failed run.
- [Manage and verify the cold archive](operations/runbooks/archive.md) - list and re-verify archived days, consult archived events, verify offline with the public key and recover a failed day.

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

- [Audit log](features/audit-log/README.md) - the read side of the audit trail: listing, search, filters, logical query/batch grouping, full SQL reconstruction with statement parts, pagination, event detail, per-instance or per-database drill-down, and signed evidence ZIP download.
- [Audit log - data model](features/audit-log/data.md) - `audit_events`, the read models built on it (including query grouping read models), and `exclusion_rules`.
- [Audit log - flows](features/audit-log/flows.md) - query with filters and pagination, event detail, drill-down, and how exclusion rules change what is stored or shown.

### Noise exclusions

- [Noise exclusions](features/noise-exclusions/README.md) - glob rules applied by the agent in its SQL query, the web and desktop editing views, preview matching and degraded-rule behaviour.

### Alarms

- [Alarms](features/alarms/README.md) - operator-defined rules evaluated over stored audit events, threshold breaches turned into incidents per rule and group, and notifications.
- [Alarms - data model](features/alarms/data.md) - `alarm_rules` and `alarm_incidents`, the alarm filter and the SMTP settings.
- [Alarms - flows](features/alarms/flows.md) - periodic evaluation, incident open and close, SMTP notification and alarm filter application.
- [Alarms - states](features/alarms/states.md) - the incident lifecycle and the stored status it moves through.

### Alert catalog

- [Recommended alarm catalog](features/alert-catalog/README.md) - ready-made alarm templates: preview and activation API, the template list, rule conditions, baseline changes and server configuration alerts.

### Notification channels

- [Notification channels](features/notification-channels/README.md) - reusable email, webhook, Slack and Teams channels, delivery retries and result categories, routing, delivery history, legacy target migration and the Settings screens.

### Agents

- [Agent audit health](features/agents/README.md) - SQL Server audit coverage health, configuration drift, health notifications, baseline snapshot, reconciliation and integrity seals, including the web and desktop Integridad views.

### Reports

- [Management reports](features/reports/README.md) - per-principal, per-instance, risk and trends reports, saved decisions, CSV/PDF export, scheduled reports managed from Reports, and the Informes views in web and desktop.

### Dashboard and attention

- [Dashboard and attention](features/dashboard-attention/README.md) - dashboard panels and filters, the additive `attention` object and «Requiere atención» band, widgets and the web and desktop Integridad views.

### Real-time updates

- [Reactive real-time updates](features/realtime/README.md) - the in-process event hub behind `GET /api/stream` (SSE) and how the web and desktop consoles refresh views, show live status and toasts, reconnect with replay/resync and keep fallback polling.

### Instances and certificates

- [Instances and certificates](features/instances-and-certificates/README.md) - the agent factory and internal CA: registering a SQL Server instance, minting and recording agent credentials, installing the agent and revoking it.
- [Instances and certificates - data model](features/instances-and-certificates/data.md) - the instance, agent and certificate tables, plus secrets and their classification.
- [Instances and certificates - flows](features/instances-and-certificates/flows.md) - register an instance, issue credentials (bundle or installer), install the agent, heartbeat and renewal, revoke an agent.
- [Instances and certificates - states](features/instances-and-certificates/states.md) - the agent, issued client certificate, instance revocation and gRPC server certificate lifecycles.

### Access control

- [Access control](features/access-control/README.md) - how an operator is let in: AD/LDAP login that becomes a session, optional TOTP MFA with recovery codes and local reset, the permanent admin token, scoped API tokens, session listing/revocation, the admin action audit trail and the roles that gate routes.
- [Access control - data model](features/access-control/data.md) - `auth_sessions`, `api_tokens`, `admin_audit`, `mfa_enrollments`, the `ldap.` directory settings, the role and policy model, and retention.
- [Access control - flows](features/access-control/flows.md) - LDAP login with MFA, credential resolution (admin token, API token, session), session validation on a route, logout, MFA enrollment/recovery, API token and session management, audit recording, and throttling/lockout.
- [Access control - states](features/access-control/states.md) - the `auth_sessions` row lifecycle, the MFA enrollment lifecycle and the scoped API token states.

### Inventory tracking

- [Inventory tracking](features/inventory-tracking/README.md) - the SQL Server catalog picture kept per agent instance and the operator workflow on it: browse databases, follow tables, generate scripts.
- [Inventory tracking - data model](features/inventory-tracking/data.md) - `inventory_tables`, `inventory_columns` and `followed_tables`, their read models, derived fields and consistency rules.
- [Inventory tracking - flows](features/inventory-tracking/flows.md) - inventory stream, ingest and store, browsing in the API and UI, following a table and generating the table audit script.
- [Inventory tracking - states](features/inventory-tracking/states.md) - followed table coverage, the inventory snapshot and the recomputed status.

### Storage and retention

- [Storage and retention](features/storage-and-retention/README.md) - the control plane's embedded SQLite database and its lifecycle: migrations, settings, storage statistics, pruning, scheduled backups with count-based retention, backup and restore.
- [Storage and retention - data model](features/storage-and-retention/data.md) - the canonical overview of the database: every table and how it relates, the schema migrations, `settings`, indexes, physical layout and retention.
- [Storage and retention - flows](features/storage-and-retention/flows.md) - startup and migration, retention pruning, encrypted backup (download and scheduled) and restore, with their failure paths.

## Diagrams and illustrations

`images/` contains SVG diagrams embedded as figures in the linked pages. Mermaid
remains the format for inline diagrams inside the documents.

- [c4-context.svg](images/c4-context.svg) — system context (C4 level 1), embedded in [System context](architecture/c4-context.md).
- [c4-containers.svg](images/c4-containers.svg) — containers (C4 level 2), embedded in [Containers](architecture/c4-containers.md).
- [audit-ingestion-flow.svg](images/audit-ingestion-flow.svg) — audit ingestion flow, embedded in [Audit ingestion](features/audit-ingestion/README.md).
- [alarm-incidents.svg](images/alarm-incidents.svg) — alarm and incident lifecycle, embedded in [Alarms](features/alarms/README.md).
- [integrity-seals.svg](images/integrity-seals.svg) — integrity seals and verification, embedded in [Audit integrity](operations/audit-integrity.md).
- [evidence-package.svg](images/evidence-package.svg) — signed evidence packages, embedded in [Signed evidence packages and scheduled reports](operations/evidence-package.md).
- [scheduled-reports-maintenance.svg](images/scheduled-reports-maintenance.svg) — scheduled reports and maintenance windows, embedded in [Management reports](features/reports/README.md).
- [dashboard-integrity-ui.svg](images/dashboard-integrity-ui.svg) — dashboard attention band and desktop Integridad view, embedded in [Dashboard and attention](features/dashboard-attention/README.md).
- [desktop-update-relaunch.svg](images/desktop-update-relaunch.svg) — desktop update and relaunch sequence, embedded in the [Release procedure](operations/release.md).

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
