---
title: Noise exclusions
owner: TBD
sources:
  - control-plane/internal/store/exclusions.go
  - control-plane/internal/api/exclusions.go
  - control-plane/internal/factory/server_filter.go
---

# Noise exclusions

Glob rules (`principal`, `database`, `action`, `object`, `client_host`,
`application`; global or per instance) that drop noisy audit events.

## Server-side filters

Rules on `principal`, `database`, `application` and `object` can also be
applied by SQL Server itself in the audit `WHERE` predicate. The exclusions API
exposes this as the additive boolean `server_side` on every rule. A rule is
only in effect on the server after the operator regenerates and runs the
`server-audit` script; until then the agent filters it. `client_host` and
`action` are always agent-side. Details and limits:
`docs/features/instances-and-certificates/flows.md`, "Server audit WHERE from
Noise exclusions".
