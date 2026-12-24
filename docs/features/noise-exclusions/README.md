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

The script's `WHERE` is a copy taken when it was generated. Narrowing, disabling
or deleting a `server_side` rule afterwards keeps hiding the old set until the
script is generated and run again.

## Preview matching

The server's preview, warnings, affected alarm rules and `excluded` badge follow
the agent's `Latin1_General_CI_AS` comparison, preferring to report more than the
agent hides. The differences are listed in `docs/api/http.md`, "Where it differs
from the agent".

A preview reads the newest events first and stops after about 5 seconds. On a
large range it then answers for the recent part only (`partial`,
`covered_from`); older events can add warnings.
