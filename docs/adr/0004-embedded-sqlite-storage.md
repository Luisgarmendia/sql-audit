---
title: 0004 — Embedded SQLite storage
owner: TBD
sources:
  - control-plane/go.mod
  - control-plane/internal/store/**
verified: da83a80
status: current
---

# 0004. Embedded SQLite storage

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** storage-and-retention, audit-log

## Context

The platform installs like a normal desktop application, so it must run without an external database and without a C compiler. Audit events arrive time-ordered and are queried globally, per instance and per database, and filtered by category and action.

## Decision

From `odd/tasks/sql-audit-platform.md` (A4), verbatim:

> **A4.** Storage: **embedded by default** via **`modernc.org/sqlite` (pure Go, cgo-free)** so
> the desktop app needs no external database and no C compiler, staying self-contained;
> time-ordered `audit_events` indexed by `instance_id` and `(category, action)`. **Optional
> external PostgreSQL** for larger deployments, selected in settings; same schema either way.
> **DuckDB** (cgo analytics) is a deferred optional add-on, not in the default build.

## Alternatives considered

| Option | Why not |
|---|---|
| External PostgreSQL as the default | The application must need no external database and no C compiler; the decision keeps PostgreSQL optional for larger deployments instead. |
| DuckDB (cgo analytics) | Deferred optional add-on, not in the default build, per the decision. |

## Consequences

- **Good:** the driver is pure Go: `control-plane/go.mod` requires `modernc.org/sqlite v1.64.0`, and `control-plane/internal/store/store.go` blank-imports it with the comment "pure Go, cgo-free driver (A4)" and opens WAL mode with a 15 s busy timeout.
- **Good:** the canonical tables are in `control-plane/internal/store/migrations/0001_init.sql`; `audit_events` carries `idx_audit_events_instance_id` and `idx_audit_events_category_action`, and migration `0005_perf.sql` adds the occurred-at, instance/occurred, failed-event partial and category/occurred indexes for query performance.
- **Bad:** exactly one process owns the database file. `controld` opens it (`store.Open(cfg.DBPath)` in `control-plane/cmd/controld/main.go`), and the web UI and desktop console read through the HTTP API instead (`web/src/lib/api.js`, `desktop/src/api.rs`).
- **Not implemented:** the optional external PostgreSQL path. The schema header in `0001_init.sql` says "Portable across SQLite and PostgreSQL", but no PostgreSQL driver or storage-engine setting exists in the current code.
- **Follow-ups:** none recorded.
