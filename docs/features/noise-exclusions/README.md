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

## How a rule is applied

SQL Server writes every event; the rule travels inside the agent's query, so SQL
Server drops the noise. If SQL Server rejects the query, the agent retries with
fewer rules. The preview before saving counts what the agent really hides.

```mermaid
---
title: Cómo funcionan las reglas de exclusión
---
flowchart LR
  subgraph g_sql["En SQL Server"]
    n_audit[("Auditoría SQL Server<br/><small>audit file (.sqlaudit)</small>")]
  end
  subgraph g_agent["Agente"]
    n_agent["Agente<br/><small>Rust, sqlaudit-agent</small>"]
  end
  subgraph g_platform["Plataforma SQL Audit"]
    n_rules["Reglas de exclusión<br/><small>API /api/exclusions</small>"]
    n_preview["Vista previa<br/><small>5 s, cuenta lo más reciente</small>"]
    n_costs(["Web y escritorio"])
    n_platform["controld<br/><small>Go, base de datos</small>"]
  end
  n_costs -->|"Pide la vista previa antes de guardar"| n_preview
  n_costs -->|"Guarda la regla si se confirma"| n_rules
  n_rules -->|"Entrega las reglas vigentes al agente"| n_agent
  n_agent ==>|"Pide eventos con las reglas en la consulta"| n_audit
  n_audit ==>|"Devuelve solo los que no cumplen la regla"| n_agent
  n_agent -->|"Envía eventos por gRPC"| n_platform
  n_platform -->|"Estima avisos y alarmas afectadas"| n_rules
  %% n_audit: docs/features/noise-exclusions/README.md
  %% n_rules: control-plane/internal/store/exclusions.go
  %% n_preview: control-plane/internal/store/exclusion_preview.go
  %% n_costs: web/src/lib/ExclusionBuilder.svelte
  %% n_agent: agent/crates/agent-core/src/exclusions.rs
  %% n_platform: control-plane/internal/rules/engine.go
```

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

## Rules SQL Server cannot run

Rules never stop the auditing. When a page query with them fails with error 191, 701,
8003, 8621, 8623, 8631 or 8632, the agent repeats it with half the rules, and
again, down to none but the self-exclusion. After a query timeout it goes
straight to none. The reduced number is kept only if the query then works, so a
failure that is not the rules' drops none. Rules that are left out hide nothing:
their events are delivered.

The agent remembers the number until the rules change (or it restarts). It logs a
warning and, while it lasts, the audit path reports
`SQL Server cannot run the exclusion rules (…)` as its last error, which the
health view shows as critical: the agent report has no warning-only field.

`action` conditions search the row's action id in literal lists built from the
mapping table, a fixed number of expressions per condition.

## Preview matching

The server's preview, warnings, affected alarm rules and `excluded` badge follow
the agent's `Latin1_General_CI_AS` comparison, preferring to report more than the
agent hides. The differences are listed in `docs/api/http.md`, "Where it differs
from the agent".

A preview reads the newest events first and stops after about 5 seconds. On a
large range it then answers for the recent part only (`partial`,
`covered_from`); older events can add warnings.
