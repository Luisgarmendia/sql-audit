---
title: Audit log
owner: TBD
sources:
  - control-plane/internal/store/query.go
  - control-plane/internal/store/store.go
  - control-plane/internal/store/event_groups.go
  - control-plane/internal/store/event_parts.go
  - control-plane/internal/store/statement_parts.go
  - control-plane/internal/store/link.go
  - control-plane/internal/store/exclusions.go
  - control-plane/internal/store/migrations/*.sql
  - control-plane/internal/api/handler.go
  - control-plane/internal/api/event_groups.go
  - control-plane/internal/api/exclusions.go
  - control-plane/internal/ingest/ingest.go
  - web/src/App.svelte
  - web/src/lib/EventsTable.svelte
  - web/src/lib/EventDrawer.svelte
  - web/src/lib/Filters.svelte
  - web/src/lib/NoiseView.svelte
  - web/src/lib/IntegrityPanel.svelte
  - proto/audit/v1/audit.proto
  - desktop/src/app/timeline_view.rs
  - desktop/src/app/noise_view.rs
verified: db5df24
status: current
---

# Audit log

The audit log is the read side of the audit trail: it lists, searches, filters
and paginates the events stored in `audit_events`, shows one event in detail,
and builds the per-instance and per-database views from the same rows
(`control-plane/internal/store/query.go`). It also owns the noise-exclusion
rules that keep matching events out of the log before they are reported
(`control-plane/internal/store/exclusions.go`).

Who uses it:

- **Operators** (`viewer` or `admin` role) through the web SPA views `audit`,
  `timeline`, `instances`, `databases` and `noise` (`web/src/App.svelte`,
  `web/src/lib/EventsTable.svelte`, `web/src/lib/EventDrawer.svelte`,
  `web/src/lib/TimelineView.svelte`, `web/src/lib/Filters.svelte`,
  `web/src/lib/NoiseView.svelte`). The desktop
  console uses the same HTTP API (`docs/architecture/c4-containers.md`) and
  provides the **Línea de tiempo** view (`desktop/src/app/timeline_view.rs`) and
  a keyboard-first two-pane noise-exclusions screen
  (`desktop/src/app/noise_view.rs`, see
  [noise exclusions](../noise-exclusions/README.md#desktop-two-pane-view)). Reads
  are open to both roles; writes to exclusion rules are admin-only because they
  are non-GET requests under an `accessReadOnly` route
  (`control-plane/internal/api/handler.go:210-211`, see
  [HTTP API § Route policies](../../api/http.md#route-policies)).
- **Agents**, which consume the enabled exclusion rules through the gRPC
  `FetchConfig` call and apply them in their SQL Server query
  (`control-plane/internal/ingest/ingest.go:372`,
  `agent/crates/agent-core/src/exclusions.rs`).
- **Other console views**, which link into a filtered audit log: alarms to
  their rule's events (`openRuleEvents`, `web/src/App.svelte:509`) and the
  dashboard to its charts (`dashboardFilterAudit`, `web/src/App.svelte:706`).
- **Integrity and reconciliation view** (`IntegrityPanel.svelte`,
  `web/src/lib/integrity.js`, `?view=integrity`;
  `desktop/src/app/integrity_view.rs`): a dedicated view in both consoles, also
  opened from the `Integridad` button on an Agents row or an integrity attention
  item; it compares delivered vs stored events per audit file and lists the
  integrity seals, with JSON export, verification and (admin only) on-demand
  sealing. Viewers keep the read-only actions. See
  [agent audit health](../agents/README.md#web-console).
- **Signed evidence download**: both consoles offer the signed evidence ZIP
  (`GET /api/evidence`) from the audit log with the current filters (desktop
  **Evidencia firmada**, shortcut `v`) and from an incident's detail with the
  incident package. See
  [Signed evidence packages](../../operations/evidence-package.md#export).
- **Timeline view**: the navigation entry "Línea de tiempo" (`view=timeline`)
  searches one account/principal and/or client IP across instances with a
  1h/24h/7d/30d/all range (`GET /api/timeline`), groups the chronological rows
  by platform-zone day (time, instance, database, category, action, principal,
  host, object, result), expands a row in the existing event detail and shows
  paging/truncated state. Account/client IP/instance/range/page are stable URL
  parameters; at least one of account or client IP is required. The event
  detail offers a "Línea de tiempo" link for its account/client IP. The desktop
  console exposes the same timeline as **Línea de tiempo**
  (`desktop/src/app/timeline_view.rs`), with principal/client IP, instance and
  range filters, platform-day groups, event detail and paging.
- **Row-count results**: access events of databases with row counts enabled show
  the derived query result from the linked batch (`query_result` in the detail,
  `query_rows`/`query_ms` as a chip in event and incident rows). An unlinked
  result shows "No se pudo determinar a qué lote corresponde" and no numbers.
  `BATCH_COMPLETED`/`RPC_COMPLETED` rows stay hidden by default; the audit
  log's advanced "incluir lotes (BATCH_COMPLETED)" filter sends
  `include_batches=1` to show them for troubleshooting, and a batch row detail
  shows its linked access events when the API supplies them.

## Logical query grouping and full SQL

- **What SQL Server emits.** SQL Server writes one audit row per audited
  action/object access and, when batch auditing (`BATCH_COMPLETED_GROUP`) is
  enabled, one `BATCH_COMPLETED`/`RPC_COMPLETED` row per batch or RPC. It does
  **not** emit one row per subquery: subqueries live inside one statement
  text. A statement longer than one audit record is split into several rows
  sharing `sequence_group_id` and increasing `sequence_number`.
- **Grouped list.** The web and desktop audit views request
  `GET /api/events?grouped=1`; a flat-view toggle preserves the current
  per-event listing. Split rows of one statement (`statementRuns`) collapse
  into **one logical row** whose `statement` is the joined full SQL, with an
  incomplete warning when parts are missing. Access events confidently linked
  to one logical batch by the existing rule (`connection_id` + database,
  batch duration window, smallest `batch_end`, statement tie-break; see
  [Audit ingestion § Row counts](../audit-ingestion/README.md#row-counts))
  collapse under **one parent row** for the batch (labelled as the base
  query/batch, never as a subquery), with its audited statements/actions as
  expandable children. Standalone events remain single rows;
  `ambiguous`/`missing` links are surfaced and never silently merge rows.
  A group carries its stable id, role, parent id, link state, child count,
  and parent/child SQL; paging pages groups, so a group never splits across
  pages. The grouped list scans a bounded recent window of matching events
  (5000 to 20000) and reports `scan_capped`; both consoles show a localized
  non-blocking notice when the window was truncated.
- **Detail and UI.** The event detail (`GET /api/events/{id}`) returns
  `split_part`, the reconstructed `joined_statement`, bounded `parts` with
  UTF-8 byte `offset`/`length`, incomplete/missing-part warnings and the
  additive `group` context (parent or standalone with its children). Both
  consoles show the **complete SQL** (`joined_statement` when split or
  reconstructed, otherwise the stored statement) once as the primary block by
  default, not hidden behind a toggle, in a bounded scrollable field like raw
  data (260 px in desktop), with a **Copiar SQL** (Copy SQL) button and an
  explicit truncation badge (`Truncada` / `[truncated]`) plus start/end
  context. Split statements show numbered parts (`Parte 1/N`) with where each
  begins/ends in the joined SQL, missing part ranges and an incomplete warning,
  without repeating the SQL text; a batch parent shows its full statement and
  expandable children, each with its own bounded SQL block and copy, and the
  group base SQL is not repeated when it matches the primary statement or the
  parent role. Copy has feedback in both consoles (web clipboard with
  fallback; desktop clipboard pattern).
- **Grouped rows are one parent plus expandable children.** The list shows a
  parent row with its count badge and expandable child rows; the `⋯` marker
  is shown **only** for genuine split statements, from the API `split_part`
  field (desktop no longer recomputes a time+session heuristic).
- **Link and bound limits.** `session_id` is reused across connections, so
  time and session alone never group or join rows. A hidden batch row can
  still act as the parent of its matched children, and in the list the child
  count reflects only children matching the request filter. Grouping is
  derived at read time without new tables or columns; migration 0049 adds
  indexes for the window order and split-part lookups. A grouped request scans
  only a bounded recent window of matching events (`min(max(5000,
  (offset+limit)*4), 20000)`, newest first) instead of the full table, plus a
  batch context bounded per instance/database to the window range and up to 24
  hours of lookahead (limits scaled from 2000 to 20000 per phase). When the
  window is truncated, `scan_capped` is true and `total` reflects the scanned
  window (`offset + len(items)`); groups straddling the window and older
  batches beyond the context bounds may be omitted (their access events stay
  standalone). Legacy split rows without `sequence_group_id` rely on the
  conservative `statementRuns` fallback; detail reconstructs at most 64 parts
  / 256 KiB. See
  [HTTP API § Grouped audit list](../../api/http.md#grouped-audit-list).

## Components (C4 level 3)

```mermaid
flowchart TB
    subgraph web["Web SPA (web/src)"]
        app["App.svelte"]
        filters["Filters.svelte"]
        events["EventsTable.svelte"]
        drawer["EventDrawer.svelte"]
        views["InstancesTable.svelte / DatabasesView.svelte"]
        noise["NoiseView.svelte"]
    end
    subgraph api["controld HTTP API (control-plane/internal/api)"]
        hEvents["handleEvents / handleEventByID"]
        hViews["handleInstances / handleDatabases / handleOverview"]
        hExcl["handleExclusions / handleExclusionSub"]
    end
    subgraph store["Store (control-plane/internal/store)"]
        qEvents["QueryEvents / EventByID / Overview"]
        qViews["ListInstances / ListDatabases"]
        qExcl["Exclusion CRUD, EffectiveExclusions, PreviewExclusion, SuggestExclusions"]
    end
    db[("SQLite controld.db<br/>audit_events, exclusion_rules, instances,<br/>agents, followed_tables, inventory_columns")]
    fetch["ingest.FetchConfig (gRPC)"]
    agent["agent-core exclusions (Rust)"]
    sql[["SQL Server audit files"]]

    app --> filters
    app --> events
    events --> drawer
    app --> views
    app --> noise
    events --> hEvents
    drawer --> hEvents
    views --> hViews
    noise --> hExcl
    hEvents --> qEvents
    hViews --> qViews
    hExcl --> qExcl
    qEvents --> db
    qViews --> db
    qExcl --> db
    agent --> fetch
    fetch --> qExcl
    agent -->|"NOT (...) predicates"| sql
```

| Component | Responsibility | Code |
|---|---|---|
| `App.svelte` | Builds the `/api` query strings, keeps filters and page in the URL, loads events, overview and options, aborts superseded requests and reports errors | `web/src/App.svelte` |
| `TimelineView.svelte` | Account/client IP timeline across instances: stable URL filters, platform-zone day groups, chronological rows, inline event detail, paging/truncated indicator | `web/src/lib/TimelineView.svelte`, `web/src/lib/timeline.js` |
| `Filters.svelte` | Filter bar: category tabs with counts, search, label, time range, instance, database, outcome, the off-by-default advanced batch filter and the grouped/flat view toggle | `web/src/lib/Filters.svelte` |
| `EventsTable.svelte` | Renders one page of logical groups (parent rows with count badge and expandable child rows) or the flat rows, the `⋯` split marker only from `split_part`, the rows chip on linked access rows, the bounded-scan notice when `scan_capped` is true in grouped mode, empty and error states | `web/src/lib/EventsTable.svelte`, `web/src/lib/QueryChip.svelte` |
| `EventDrawer.svelte` | Expanded event detail: full SQL primary block with copy and truncation badge, numbered parts with offsets and missing/incomplete warnings, group children for a batch, "Resultado de la consulta" block (rows, duration, tables touched in order), raw JSON | `web/src/lib/EventDrawer.svelte`, `web/src/lib/rowCounts.js` |
| `InstancesTable.svelte` / `DatabasesView.svelte` | Instance and database summaries; drill into the log | `web/src/lib/InstancesTable.svelte`, `web/src/lib/DatabasesView.svelte` |
| `NoiseView.svelte` | Exclusion suggestions, preview, rule create/edit/enable/delete | `web/src/lib/NoiseView.svelte` |
| `handleEvents` / `handleEventByID` | HTTP validation, filter mapping, response shaping | `control-plane/internal/api/handler.go:363`, `handler.go:447` |
| `handleInstances` / `handleDatabases` / `handleOverview` | Instance and database lists, scoped totals | `handler.go:515`, `handler.go:552`, `handler.go:623` |
| `handleExclusions` / `handleExclusionSub` | Exclusion CRUD, preview, suggestions | `control-plane/internal/api/exclusions.go:104`, `exclusions.go:146` |
| `QueryEvents` / `EventByID` / `Overview` | SQL filters, ordering, pagination, scoped aggregates | `control-plane/internal/store/query.go:183`, `query.go:221`, `query.go:235` |
| `QueryEventGroups` / `EventGroupForEvent` / `EventParts` | Logical query groups, split-statement collapse (`statementRuns`), batch parent/children, full SQL reconstruction and part offsets | `control-plane/internal/store/event_groups.go`, `event_parts.go`, `statement_parts.go` |
| `ListInstances` / `ListDatabases` | Instance and database read projections | `query.go:289`, `query.go:352` |
| Exclusion store | Validation, CRUD, effective rules, preview, suggestions | `control-plane/internal/store/exclusions.go:207`, `exclusions.go:289`, `exclusions.go:408`, `exclusions.go:440` |

## External dependencies

- **SQLite**, embedded in `controld` through `modernc.org/sqlite`
  (`control-plane/internal/store/store.go:10`); the log tables live in
  `controld.db` (`store.go:59`).
- **SQL Server**, where the agent's exclusion predicates run so excluded rows
  are not read into the platform (`agent/crates/agent-core/src/exclusions.rs:1`);
  SQL Server still writes them to the `.sqlaudit` files.
- **`followed_tables` and `inventory_columns`**, written by the inventory and
  followed-table features; the `label` filter joins them
  (`control-plane/internal/store/query.go:137-151`). They are documented in
  `docs/features/inventory-tracking/` (planned).
- **Retention**, which deletes old events (`DeleteEventsBefore`,
  `control-plane/internal/store/storage.go:135`); it is documented in
  `docs/features/storage-and-retention/` (planned).

## Documents

- [Data](data.md): the `audit_events` and `exclusion_rules` tables, the `Event`,
  `EventFilter`, `Instance` and `Database` read models, indexes and retention.
- [Flows](flows.md): query with filters and pagination, event detail,
  per-instance/per-database drill-down, and the effect of an exclusion rule.
- `states.md` is not part of this feature: no lifecycle state machine exists.
  Events are append-only rows with no status column
  (`control-plane/internal/store/migrations/0001_init.sql:26-43`), and an
  exclusion rule only carries an `enabled` flag
  (`control-plane/internal/store/migrations/0004_exclusions.sql:11`).

## See also

[HTTP API](../../api/http.md) · [gRPC audit API](../../api/grpc-audit.md) ·
[Data classification](../../security/data-classification.md)

## Open questions

- Owner of this document: `TBD (owner: repository maintainer)`.
- The control-plane preview matches globs with `GlobMatch` (`*` and `?` only,
  `control-plane/internal/store/exclusions.go:132`) while the agent also
  honours `[*]`, `[?]` and `[[]` literals and caps patterns at 512 characters
  (`agent/crates/agent-core/src/exclusions.rs`). Should the console accept and
  preview the agent's full syntax? `TBD (owner: product)`.
- A bad preview range is answered with `range must be 24h, 7d or 30d`
  (`control-plane/internal/api/exclusions.go:94`), but the store also accepts
  `1h` and rejects `all` (`exclusionWindow` uses `dashboardRanges`,
  `control-plane/internal/store/exclusions.go:355`). Which range set is
  intended? `TBD (owner: API owner)`.
