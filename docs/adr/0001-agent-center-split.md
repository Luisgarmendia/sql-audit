---
title: 0001 — Agent/center split
owner: TBD
sources:
  - agent/crates/agent-core/src/**
  - control-plane/internal/rules/**
  - control-plane/cmd/controld/main.go
verified: da83a80
status: current
---

# 0001. Agent/center split

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** audit-ingestion (agent pipeline), alarms (rules engine)

## Context

The platform runs one agent per database server while the operator changes audit policy and alarm rules in one place. Correlation or rule evaluation inside the agent would make every policy change a fleet-wide agent upgrade and would duplicate the same logic in every deployed binary.

## Decision

From `odd/tasks/sql-audit-platform.md` (A1), verbatim:

> **A1.** Agent/center split. The agent only collects, buffers and reports; it holds **no
> business logic**. All correlation, rules and alarms live in the central platform, so rules
> change without redeploying agents.

## Alternatives considered

None recorded in the source decision.

## Consequences

- **Good:** alarm rules and correlation live in one process. `Engine.Evaluate` (`control-plane/internal/rules/engine.go`) lists the rules from the store and evaluates the enabled ones on every tick, so a rule change applies without touching agents.
- **Good:** the agent stays a small pipeline, `Source` → `DiskBuffer` → `Reporter`, as documented in `agent/crates/agent-core/src/lib.rs`.
- **Bad:** every event crosses the network before it can be correlated; the agent's bounded on-disk buffer (S8, `agent/crates/agent-core/src/buffer.rs`) is what covers disconnection.
- **Follow-ups:** none recorded.

The agent still applies centrally configured exclusion rules before reporting (`agent/crates/agent-core/src/exclusions.rs`, fed by `AuditConfig.exclusions` in `proto/audit/v1/audit.proto`). That is a filter delegated by the control plane, not local rule or alarm logic; the `Source` trait documentation (`agent/crates/agent-core/src/source.rs`) states "no correlation, rules or severity decisions (ADR A1)".
