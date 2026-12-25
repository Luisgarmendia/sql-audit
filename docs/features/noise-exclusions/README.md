---
title: Noise exclusions
owner: TBD
sources:
  - control-plane/internal/store/exclusions.go
  - control-plane/internal/api/exclusions.go
  - control-plane/internal/factory/server_filter.go
  - control-plane/internal/store/exclusion_preview.go
  - web/src/lib/NoiseView.svelte
  - desktop/src/app/noise_view.rs
verified: db5df24
status: current
---

# Noise exclusions

Glob rules (`principal`, `database`, `action`, `object`, `client_host`,
`application`; global or per instance) that drop noisy audit events.

## How a rule is applied

SQL Server writes every event to its `.sqlaudit` files, including the ones an
exclusion matches: excluded events stay on disk. The rule travels inside the
agent's query, so the agent does not read (and the platform never receives)
events matching it. If SQL Server rejects the query, the agent retries with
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

## Only the agent filters

Exclusion rules are applied only by the agent, inside its SQL query. There is
no server-side filter: changing, disabling or deleting a rule stops hiding it
on the next config refresh (in ~60 s, at most one minute) without regenerating
or running any script. All fields (`principal`, `database`, `action`, `object`,
`client_host`, `host_name`, `application`) behave the same way.

The `server-audit` script never writes, replaces or removes the SQL Server
audit `WHERE` predicate, and it no longer reads or validates the exclusion
rules. A new audit is created without a `WHERE`; the predicate of an existing
audit belongs to the operator and is left untouched (a hand-made predicate with
many `NOT LIKE` clauses survives re-runs). The API keeps the additive boolean
`server_side` on every rule in its JSON for compatibility, always `false`.
Details:
`docs/features/instances-and-certificates/flows.md`, "Server audit WHERE
(owned by the operator)".

### Migration: predicates written by earlier versions

Versions up to 0.1.45 could write exclusion clauses into the audit `WHERE` when
their `server-audit` script was run. The 0.1.46 script does not guess: it leaves
the current predicate as is, prints it (when present) and includes this
guidance in its comments to restore the operator's own filter:

```sql
SELECT predicate FROM sys.server_audits WHERE name = N'SqlAuditPlatform';
ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = OFF);
ALTER SERVER AUDIT [SqlAuditPlatform] WHERE <su filtro>;
-- or, to remove any filter:
ALTER SERVER AUDIT [SqlAuditPlatform] REMOVE WHERE;
ALTER SERVER AUDIT [SqlAuditPlatform] WITH (STATE = ON);
```

The statements switch the audit `OFF` and back `ON` as shown. If the current
predicate should stay, do nothing: the agent applies the exclusions anyway and
the script never removes or replaces it.

### Disk note

Excluded events are still written by SQL Server to the `.sqlaudit` files and
consume the same disk space and rollover as any other event. Exclusions only
stop the agent from reading them into the platform; size the audit folder and
retention accordingly.

## Web console

The approved redesign (`design/exclusions-redesign/01-web-exclusions.html`) keeps
the safety flow: every suggestion exclusion and rule re-enable still previews and
requires confirmation before saving (preview/confirm panels unchanged). Above the
content, three KPI cards read `GET /api/exclusions/overview?instance_id=&range=24h|7d|30d|all`:
active rules, events hidden in the range and alarms that would lose events; a
partial overview shows the label from the web i18n (`estimado` in ES,
`estimated` in EN) on the hidden count and a "desde <fecha>" / "from <fecha>"
line with the covered-from instant. Two tabs separate
`Sugerencias (n)` from `Reglas (n)`. Sugerencias is a master-detail view: the left
list shows all seven fields with their value counts (zeros included) and the
selected field is highlighted; the right pane lists the selected field's values
sorted by count with a bar, count, percentage, text filter, `Excluir…` button or
the existing `excluido` badge. Reglas keeps the existing table, editor and
actions. Tabs, fields and values use buttons, labelled inputs, `role="tablist"`
and ARIA state, and the layout collapses to one column on narrow widths. Strings
are available in ES and EN.

## Desktop two-pane view

The desktop console (`desktop/src/app/noise_view.rs`) uses the same overview and
suggestions APIs in a keyboard-first two-pane screen, 900×600:

- **Paneles Campos | Valores**: the left Campos pane lists all seven fields with
  value counts (zeros included); the right Valores pane lists the selected
  field's values sorted by count with bar, count, percentage, text filter and
  `Excluir…` (or the `excluido` badge).
- **Keyboard**: `Tab` / `Shift+Tab` switches pane (Campos → Valores → Reglas),
  `↑`/`↓` selects a field or value, `Enter` or `x` excludes the selected value,
  `e` toggles/enables a rule after its preview, `m` edits a rule, `d` deletes a
  rule (press again to confirm), `n` opens a new rule form, `/` focuses the
  value filter, `i` changes scope and `t` changes range.
- **Footer KPIs**: the footer reads `GET /api/exclusions/overview` and shows
  active rules, hidden events in the range and affected alarms; when the
  overview is partial it appends the covered-from instant as
  `parcial desde <fecha>`.
- Confirm panels keep the same preview/warning/irreversible notice and
  confirmation flow as the web view; rules remain editable and enable/disable/
  delete shortcuts act only where allowed.

## Rules SQL Server cannot run

Rules never stop the auditing. When a page query with them fails with error 191, 701,
8003, 8621, 8623, 8631 or 8632, the agent repeats it with half the rules, and
again, down to none but the self-exclusion. After a query timeout it goes
straight to none. The reduced number is kept only if the query then works, so a
failure that is not the rules' drops none. Rules that are left out hide nothing:
their events are delivered.

The agent remembers the number until the rules change (or it restarts), and it
retries the full rule set after a wait starting at 10 minutes and doubling up to
60 minutes. A rule change or startup retries the full set immediately; a
successful full retry clears the degraded state and resets the wait to 10
minutes. While reduced, the agent reports `degraded_message` in the audit health
(how many rules apply, the SQL Server cause and when the full set will be
retried), never in `last_error_message`/`last_error_code`. The control plane maps
it to warning `exclusions_degraded` with that exact message; it does not suppress
other health reasons. Old agents that put the text in `last_error_message` still
show critical `read_error` as before.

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
