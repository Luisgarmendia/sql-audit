# Architecture docs init

Document the SQL Audit Platform under `docs/` with the architecture-docs skill: system documents, API contracts and one folder per feature, every claim grounded in code.
Delivery: ask-on-risk; about 38 documents, nothing published in this session.

## Specs

S1 (user, verbatim): `init` - the architecture-docs skill's init command.
S2 (user, verbatim): "Build the full tree as proposed" - every document of the confirmed tree (S11) is in scope.
S3 (user, verbatim): "Seed from odd/tasks decisions" - `docs/adr/` is seeded from the ADRs already written in `odd/tasks/sql-audit-platform.md`.
S4 (user, verbatim): "Leave it, link as legacy" - `docs/architecture.md` is never edited; `docs/README.md` links it as the original document.
S5 Existing human docs are never deleted or rewritten: `docs/architecture.md`, `docs/engineering-standards.md`, `odd/`, `skills/`, `README.md`.
S6 Documents are English Markdown (repository convention) with Mermaid diagrams limited to `flowchart`, `sequenceDiagram`, `stateDiagram-v2`, `erDiagram`, `classDiagram`.
S7 Every document carries front matter: `title`, `owner` (or TBD), `sources`, `verified` (short HEAD at check time), `status`.
S8 Every statement is grounded in code with `path:symbol` or `path:line` evidence. Ungroundable values are `TBD (owner: ...)` plus an Open questions entry; deductions are marked `> Inferred: ...`.
S9 One fact, one place: a feature owns its entities and other documents link to it.
S10 User-visible strings, flag names, env vars, routes, table names and error messages are preserved exactly as the code has them.
S11 The confirmed tree:

```text
docs/
├── README.md                map: project, local run, every document linked
├── glossary.md
├── architecture/
│   ├── c4-context.md        people, SQL Server, SMTP, LDAP, operator console
│   ├── c4-containers.md     controld, agent, web SPA, desktop console, proto, installer
│   ├── deployment.md        host installer, Windows services, ports, data dir, loopback API
│   └── nfr.md               only numbers grounded in code/config; the rest TBD + owner
├── adr/
├── security/
│   ├── auth.md              LDAP, sessions, roles/policy, admin token
│   ├── data-classification.md   SQL text in events, credentials, master key, certs, backups
│   └── threat-model.md      mTLS, internal CA, revocation, encrypted backup, loopback
├── operations/
│   ├── local-setup.md       make targets, web dev, desktop app, agent.conf
│   ├── deploy-and-rollback.md   installer, service install/uninstall, rollback
│   ├── config.md            every controld flag/env, agent.conf key, desktop/web setting
│   ├── errors.md            error surfaces and where each comes from
│   └── runbooks/
│       ├── backup-and-restore.md
│       ├── revoke-an-agent.md
│       └── reinstall-an-agent.md
├── api/
│   ├── grpc-audit.md        AuditService from proto/audit/v1/audit.proto
│   └── http.md              routes + access policy from internal/api/handler.go
└── features/
    ├── audit-ingestion/         README, data, states (buffer/connection), flows (report, reconnect, renewal)
    ├── audit-log/               README, data (events, filters, exclusions), flows (query, views)
    ├── alarms/                  README, data (rules, incidents, filters, SMTP), states (incident), flows
    ├── instances-and-certificates/  README, data, states (cert/agent lifecycle), flows (register, install, revoke)
    ├── access-control/          README, data (sessions, LDAP), flows (login, session, role check)
    ├── inventory-tracking/      README, data (inventory, followed tables), flows (stream, follow, script)
    └── storage-and-retention/   README, data (canonical ERD + dictionary), flows (migrate, prune, backup)
```

S12 `docs/README.md` is written last and links every document with one line each.
S13 `node C:/Users/lfernandez/.gentle-shell/agent/git/github.com/ismaelosuna7824/gentle-architecture-docs/skills/architecture-docs/scripts/docs-check.mjs` runs from the repository root and its findings are fixed.

## Tasks

T1  Create this document; mirror it in Engram (`odd/architecture-docs/tasks`).  S1  gentle-ai-worker + parent  commit: pending
T2  docs/architecture/: c4-context.md, c4-containers.md, deployment.md, nfr.md.  S2,S6-S10  gentle-ai-worker  commit: pending
T3  docs/security/: auth.md, data-classification.md, threat-model.md.  S2,S6-S10  gentle-ai-worker  commit: pending
T4  docs/operations/: config.md, errors.md.  S2,S6-S10  gentle-ai-worker  commit: pending
T5  docs/api/: grpc-audit.md, http.md.  S2,S6-S10  gentle-ai-worker  commit: pending
T6  docs/operations/: local-setup.md, deploy-and-rollback.md.  S2,S6-S10  gentle-ai-worker  commit: pending
T7  docs/features/audit-ingestion/.  S2,S6-S10  gentle-ai-worker  commit: pending
T8  docs/features/audit-log/.  S2,S6-S10  gentle-ai-worker  commit: pending
T9  docs/features/alarms/.  S2,S6-S10  gentle-ai-worker  commit: pending
T10 docs/features/instances-and-certificates/.  S2,S6-S10  gentle-ai-worker  commit: pending
T11 docs/features/access-control/.  S2,S6-S10  gentle-ai-worker  commit: pending
T12 docs/features/inventory-tracking/.  S2,S6-S10  gentle-ai-worker  commit: pending
T13 docs/features/storage-and-retention/.  S2,S6-S10  gentle-ai-worker  commit: pending
T14 docs/operations/runbooks/: backup-and-restore.md, revoke-an-agent.md, reinstall-an-agent.md.  S2,S6-S10  gentle-ai-worker  commit: pending
T15 docs/adr/: seed from odd/tasks/sql-audit-platform.md.  S3,S6-S10  gentle-ai-worker  commit: pending
T16 docs/glossary.md.  S2,S6-S10  gentle-ai-worker  commit: pending
T17 docs/README.md: the map, written last.  S12  gentle-ai-worker  commit: pending
T18 Fix the docs-check findings.  S13  gentle-ai-worker  commit: pending

## Log

L1 (user): invoked the architecture-docs skill with `init`.
L2 (user): plan answers, verbatim: "Build the full tree as proposed"; "Seed from odd/tasks decisions"; "Leave it, link as legacy".
L3 (parent): repository mapped (containers, features, data layer, API surface, config, existing docs); plan proposed and confirmed by L2.
L4 (parent): work-unit commits made on branch docs/architecture-docs; delivery shape not chosen (nothing published).
