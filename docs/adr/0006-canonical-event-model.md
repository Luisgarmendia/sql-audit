---
title: 0006 — Canonical event model as the central contract
owner: TBD
sources:
  - proto/audit/v1/audit.proto
  - control-plane/internal/store/migrations/**
  - control-plane/internal/store/store.go
verified: da83a80
status: current
---

# 0006. Canonical event model as the central contract

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** audit-ingestion, audit-log, alarms, storage-and-retention

## Context

The Rust agent, the Go ingest service, the store, the rules engine and the UI all exchange the same event. Without one definition each boundary would drift, and every engine would leak its own shape downstream.

## Decision

From `odd/tasks/sql-audit-platform.md` (A6), verbatim:

> **A6.** Canonical event model is the central contract. It is defined once (proto + SQL
> schema) in Phase 0 and every other component depends on it.

## Alternatives considered

None recorded in the source decision.

## Consequences

- **Good:** `AuditEvent` is defined once in `proto/audit/v1/audit.proto`, with the `Engine` and `Category` enums; the agent uses the generated types through its `pb` module (`agent/crates/agent-core/src/lib.rs`) and the control plane uses `control-plane/internal/pb/audit/v1`.
- **Good:** the SQL mirror is the `audit_events` table in `control-plane/internal/store/migrations/0001_init.sql`, with the dedup key `(instance_id, sequence_no)` and the `Event` struct in `control-plane/internal/store/store.go`.
- **Bad:** changes must stay additive and compatible. `application_name` (migration 0004) and `statement` (migration 0013) were added later as new columns and proto fields.
- **Follow-ups:** none recorded.
