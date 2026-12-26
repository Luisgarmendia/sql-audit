---
title: Dashboard and attention
owner: TBD
sources:
  - control-plane/internal/store/dashboard.go
  - control-plane/internal/store/dashboard_attention.go
  - control-plane/internal/api/dashboard.go
  - control-plane/internal/api/dashboard_attention.go
  - control-plane/internal/store/migrations/0040_audit_resilience.sql
  - control-plane/internal/store/migrations/0042_evidence_reports_maintenance.sql
  - web/src/lib/Dashboard.svelte
  - web/src/lib/attention.js
  - web/src/lib/i18n.attention.js
  - web/src/lib/IntegrityPanel.svelte
  - desktop/src/api.rs
  - desktop/src/app.rs
  - desktop/src/app/integrity_view.rs
verified: db5df24
status: current
---

# Dashboard and attention

The dashboard (*Panel* in the desktop console) is the operational overview of
the control plane in the web and desktop clients. Both read
`GET /api/dashboard`; its response fields, range predicates and errors are
documented in [HTTP API § Overview and dashboard](../../api/http.md#overview-and-dashboard).
Since v0.1.53 the response carries an additive `attention` object that drives
the «Requiere atención» band and its integrity, delivery and baseline widgets.
Both consoles expose Integrity as a dedicated view (**Integridad** in the desktop
sidebar since v0.1.54; **Integridad** / **Integrity** as `?view=integrity` after
Reports in the web console), reached from those findings.

![Dashboard attention band and desktop Integridad view](../../images/dashboard-integrity-ui.svg)

Figure — Dashboard attention band, operational widgets and the desktop Integridad view.

## Dashboard panels

The dashboard shows the selected window and optional instance filter:

- **Range and instance filters.** `range` is `1h`, `24h` (default), `7d`, `30d`
  or `all`; day-length buckets start at local midnight in the platform time
  zone. The `instance` filter scopes the dashboards; the API also accepts
  `database`.
- **Summary counters and deltas.** Totals for events, failed events, failed
  logins, DDL and permission events, compared with the previous window when it
  is available (the console shows up/down/flat percentage deltas; `all` and
  missing previous values are neutral).
- **Activity series.** Buckets with per-category counts and failed events, used
  by the activity chart; clicking a bucket or counter drills into the audit log
  with the same range and filters.
- **Breakdowns.** Counts by database, top objects and top applications; failed
  logins by principal and client host.
- **Alarms and incidents.** Open and acknowledged incident counts and the
  recent incidents list, linking to Alarms; the HTTP API also returns the
  latest incident.
- **Recent changes.** The latest DDL/permission-style changes with time,
  instance, database, action, principal and object, opening their event detail.
- **Fleet.** Registered instances, online/offline agents and instances without
  an agent, plus one row per instance with its agent state, last activity and
  events in range.
- **Fleet health.** Agents by version, certificates expiring within 30 days and
  instances without an inventory snapshot; the console also shows the agent
  audit-health card.

With the `instance` filter set, `incidents`, `fleet`,
`instances_without_inventory` and `agents_by_version` are scoped to that
instance, and the attention data is scoped as described below. Without the
filter these fields keep their previous fleet-wide behaviour, and all other
dashboard fields keep their existing scoping.

## The additive `attention` object

`attention` is always present in responses from a control plane that supports
it, with stable JSON types (`[]` arrays and `null`, never omitted). It is
backward compatible: clients ignore the unknown key on older servers, and an
older control plane omits it entirely. The web and desktop clients tolerate
that absence by hiding the band instead of failing.

### Attention items

`attention.items` is an array of at most 50 findings ordered by severity
`critical` > `warn` > `info`, then `last_at` descending. Each item has:

`{kind, code, severity, instance_id, instance_name, count, last_at}`

`kind` is `agent`, `integrity`, `delivery` or `baseline`; nullable fields are
`null`, `count` is at least 1, and `last_at` is RFC3339 or `null`.

| Code | Kind | Severity | Meaning |
|---|---|---|---|
| `agent_offline` | `agent` | critical | Agent has not reported for more than 5 minutes (from agent health, current state; `last_at` is the last heartbeat). |
| `audit_error` | `agent` | critical | Audit read error, disabled audit or stopped audit; the three health reasons share this panel code (current state). |
| `coverage_at_risk` | `agent` | warn | Audit lag reaches at least half of the estimated coverage window (current state). |
| `coverage_exceeded` | `agent` | critical | Audit lag reaches the full coverage window, so audit files may already be rolling over (current state). |
| `exclusions_degraded` | `agent` | warn | SQL Server rejected some exclusion rules and the agent is applying fewer (current state). |
| `integrity_invalid` | `integrity` | critical | Chain verification found mismatches in `from..to` for the instance; `count` is the number of mismatches (at least 1), `last_at` the latest seal time when known. |
| `integrity_missing_hours` | `integrity` | warn | Closed UTC hours in `from..to` have no seal for the instance; `count` is the missing hours and `last_at` the latest seal time when known. The current open UTC hour is excluded because it cannot be sealed yet. |
| `deliveries_failed` | `delivery` | warn | One global item: failed notification deliveries of all sources created in `from..to`; `count` is the number of failures and `last_at` the latest failed `created_at`. Instance fields are `null`. |
| `baseline_changes` | `baseline` | info | Baseline changes detected in `from..to`; `count` is the number of changes and `last_at` the latest `detected_at`. Instance fields are set only when the `instance` filter is set. |

Agent findings come from the same health evaluation as `GET /api/agents`, one
item per reported problem; they carry the instance id and name. Integrity
findings are per affected instance and use the range `from..to` and the same
verification logic as `GET /api/integrity/verify`. Integrity missing hours are
counted only up to the start of the current UTC hour (capped by `to`), so an
open hour never raises a warning.

### Widgets and maintenance notice

- **`attention.integrity`** — `{last_seal_at, missing_hours, instances}`.
  `instances` lists every known instance (or only the filtered instance) as
  `{instance_id, name, last_seal_at, missing_hours, valid}`. `missing_hours`
  counts closed hours missing a seal in `from..to`, excluding the current open
  UTC hour. `valid` is the chain verification result over the range (the same
  logic as `GET /api/integrity/verify`; `false` when mismatches exist, `null`
  only when verification cannot be computed). Top-level `last_seal_at` and
  `missing_hours` summarize the in-scope instances.
- **`attention.deliveries`** — `{failed, last_failed_at}` for failed
  deliveries created in `from..to` (global, as the corresponding item).
- **`attention.baseline`** — `{changes, last_change_at}` for baseline changes
  detected in `from..to` within scope.
- **`attention.maintenance_active`** — maintenance windows active at request
  time (`starts_at <= now < ends_at`) as
  `{id, instance_id, instance_name, starts_at, ends_at, note}`. With the
  `instance` filter set it includes that instance's windows and global
  (`instance_id: null`) windows; otherwise all active windows.

### Range and current-state semantics

Integrity data, failed deliveries, baseline changes and their findings use the
dashboard range `from..to`. Agent health findings and active maintenance windows
are evaluated at request time (current state), not over the selected range.

With the `instance` filter set, the agent, integrity and baseline findings,
integrity instances and maintenance windows are limited to that instance
(maintenance also includes global windows); the failed-deliveries item and
widget stay fleet-wide. Without the filter, the attention data covers the whole
fleet as before.

Limitations:

- Failed deliveries are counted globally even when an instance filter is set,
  because notification deliveries do not store the instance.
- Agent findings and active maintenance windows reflect current state, not the
  selected dashboard range.
- An older control plane omits `attention`; clients then show the dashboard
  without the band and widgets.

## Web console

In the web console the band is titled «Requiere atención» (Spanish) or
"Attention required" (English), with the subtitle «estado actual» / "current
state". Each item shows its severity («crítico», «advertencia», «información»),
a localized code label (unknown codes use a generic label with the code),
instance and count/time when present. When there are no items and no active
maintenance window the band shows «Todo en orden — nada requiere atención»
(“All clear — nothing requires attention”).

Actionable items are rendered as buttons; `baseline` items are static
information only. Navigation:

- **Agent findings** — open Agentes filtered to the item's instance (or Agentes
  without a filter if the item has none).
- **Integrity findings** — open the **Integridad** view with the item's instance
  preselected (or its first known instance when the item has none).
- **Failed deliveries** — open Ajustes, which contains the notification
  channels and delivery history sections.
- **Active maintenance windows** — a separate «Mantenimiento activo» list whose
  entries open Alarms, where the «Ventanas de mantenimiento» section lives.
- **Baseline changes** — information only, with no destination.

The band uses native buttons and standard keyboard navigation (`Tab` to reach
an item, `Enter` or `Space` to activate it). The integrity widget shows the
last seal, missing hours and the list of invalid instance names when
`valid === false`.

## Desktop console

The desktop console uses Spanish labels throughout. Its band is titled
`REQUIERE ATENCIÓN`; when the attention object is present and there are no
findings and no active maintenance windows it shows `● todo en orden: sin
elementos que requieran atención`. Rows show severity (`crítico`,
`advertencia`, `info`), the localized code label, instance, count and relative
time, and an action label (`Abrir Agentes ›`, `Abrir Integridad ›`,
`Abrir Ajustes ›`) on actionable rows. Unknown codes fall back to the raw code
(or `Elemento de atención` when empty), and malformed severities render as
`atención`. The widgets show «Último sello», «Horas sin sellar» and «Instancias
inválidas» (count), failed deliveries, and baseline changes with their last
times; active maintenance windows appear as `Mantenimiento activo · <instance>
· <start> – <end> · <note>` notices in platform-local time.

The band is the `DashboardPane::Attention` pane of the keyboard-navigable
dashboard:

- `j`/`k` or `↓`/`↑` move the selection among **actionable** rows.
- `Tab` changes pane; the attention pane only joins the cycle when it has
  actionable rows, so an all-clear or information-only band is skipped.
- `Enter` or `Space` activates the selected row.
- Other keys keep their global meaning (`t` range, `r` refresh, number keys
  switch views).

Non-actionable rows (baseline changes) remain visible but are not selectable;
active maintenance notices are non-actionable (maintenance windows are managed
from Alarms → **Mantenimiento**). Actionable rows also respond to a click.

Desktop destinations:

- **Agent findings** — Agentes filtered to the instance.
- **Integrity findings** — the **Integridad** view with the instance
  preselected (since v0.1.54).
- **Failed deliveries** — Ajustes, where the notification channels and
  delivery history sections live.
- **Baseline changes and active maintenance** — information only; maintenance
  windows are managed from Alarms → **Mantenimiento** (see
  [Maintenance windows](../alarms/README.md#maintenance-windows)).

## Desktop Integridad view

Since v0.1.54 the desktop sidebar has an **Integridad** entry at parity with the
web **Integridad** view:

- **Instance picker.** Lists registered instances (and agent instances) and
  falls back to the first known instance; attention integrity items open the
  view with their instance preselected.
- **Summary and seals.** Shows the seal count, last seal and «Horas cerradas sin
  sello» for the selected instance, then the seals table with period in the
  platform zone, event count and shortened hash.
- **Reconciliation.** Shows the summary (files, delivered, stored, state) and
  per-file rows with state `ok`, `falta` or `sobra`.
- **Verificar.** Verifies the listed seal range, or the last 24 hours when the
  instance has no seals, and shows the valid period count or each mismatch with
  its reason (`event_count_mismatch`, `hash_mismatch`, `prev_hash_mismatch`).
- **Sellar ahora.** Administrator-only (`POST /api/integrity/seal` with
  `{"instance_id":"<id>"}`); it seals all pending closed hours of the selected
  instance, which can take a while with long history. Viewers see it disabled
  with the administrator hint and can still list seals, verify, export and read
  reconciliation. Use the API with explicit `from`/`to` for a specific range.
- **Keys and refresh.** `i` opens the instance picker, `s` seals, `e` exports
  JSON, `v` verifies, `r` refreshes, `j`/`k` select seal rows and `F2` changes
  the theme; read errors show a retry action.
- **Exportar JSON.** Downloads `GET /api/integrity/seals?instance_id=<id>&format=json`
  and asks for a save location when available; offline evidence and archive
  verification remain available through the `controld` CLI (`verify-evidence`,
  `verify-archive`).

## Web Integrity view

The web **Integridad** view is a first-class navigation item (`?view=integrity`,
after Reports), also opened from the `Integridad` button on an Agents row or from
an integrity attention item with the instance preselected. It has an instance
selector, the selected instance's missing seal hours from the dashboard
`attention` data, a seals summary, a refresh button and the `i` (instance), `s`
(seal), `v` (verify) and `r` (refresh) shortcuts. It hosts `IntegrityPanel.svelte`,
which loads the reconciliation and seals endpoints for the instance and offers
**Reconciliación**, **Sellos**, `Verificar` (same range rule as the desktop
view), `Exportar JSON` and `Sellar ahora` (admin only, disabled for viewers).
Read failures show a retry action; sealing, export and verification errors appear
next to their controls; strings are available in Spanish and English. Full API
shapes are in
[HTTP API § Integrity and reconciliation](../../api/http.md#integrity-and-reconciliation).

## Related documents

- [HTTP API § Overview and dashboard](../../api/http.md#overview-and-dashboard)
- [Agent audit health](../agents/README.md) — reason codes, thresholds and
  notifications behind agent findings.
- [Alarms](../alarms/README.md#maintenance-windows) — maintenance windows and
  alarm notifications.
- [Audit integrity operations](../../operations/audit-integrity.md) — sealing,
  verification, off-site export and reconciliation readings.
- [Signed evidence packages and scheduled reports](../../operations/evidence-package.md)
- [Management reports](../reports/README.md)
- [Audit log](../audit-log/README.md)
