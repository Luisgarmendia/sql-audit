---
title: 0005 — Multi-engine Source abstraction
owner: TBD
sources:
  - agent/crates/agent-core/src/source.rs
  - agent/crates/agent-core/src/sqlserver.rs
  - proto/audit/v1/audit.proto
verified: da83a80
status: current
---

# 0005. Multi-engine Source abstraction

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** audit-ingestion (agent collection)

## Context

v1 audits SQL Server only, but the platform is multi-engine by design. The store, rules engine and UI must not learn which engine produced an event, or every new engine would touch every layer.

## Decision

From `odd/tasks/sql-audit-platform.md` (A5), verbatim:

> **A5.** Multi-engine via a `Source` trait in the agent. Every engine normalizes into the
> **same canonical event model**; nothing downstream (store, rules, UI) knows the source
> engine. New engines are additive, never a rewrite.

## Alternatives considered

| Option | Why not |
|---|---|
| A per-engine rewrite of the pipeline | The decision rejects it: new engines are additive, never a rewrite. |

## Consequences

- **Good:** collection is behind the `Source` trait (`agent/crates/agent-core/src/source.rs`); `SqlServerSource` (`agent/crates/agent-core/src/sqlserver.rs`) is the only engine implementation today, which matches the v1 scope, and `MockSource` (`agent/crates/agent-core/src/mock.rs`) is a test source.
- **Good:** `Engine` in `proto/audit/v1/audit.proto` already names `ENGINE_SQL_SERVER`, `ENGINE_POSTGRES`, `ENGINE_MYSQL` and `ENGINE_ORACLE`; adding a source needs no contract change.
- **Bad:** each engine must normalize into the canonical event model, and no downstream component may special-case one.
- **Follow-ups:** PostgreSQL, MySQL and Oracle sources are Phase 4 tasks in `odd/tasks/sql-audit-platform.md`.
