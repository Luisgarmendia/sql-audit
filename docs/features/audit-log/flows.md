---
title: Audit log - flows
owner: TBD
sources:
  - control-plane/internal/store/query.go
  - control-plane/internal/store/event_groups.go
  - control-plane/internal/store/event_parts.go
  - control-plane/internal/store/statement_parts.go
  - control-plane/internal/store/link.go
  - control-plane/internal/store/exclusions.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/api/event_groups.go
  - control-plane/internal/api/exclusions.go
  - control-plane/internal/ingest/ingest.go
  - web/src/App.svelte
  - web/src/lib/format.js
  - web/src/lib/constants.js
  - web/src/lib/NoiseView.svelte
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/exclusions.rs
verified: 60577a0
status: current
---

# Flows

Every route, parameter and error string of the HTTP surface is listed in
[HTTP API](../../api/http.md); this document follows the flows the audit log adds
on top of it.

## Query with filters and pagination

```mermaid
sequenceDiagram
    autonumber
    actor Op as Operator
    participant App as App.svelte
    participant API as controld /api
    participant St as store.Store
    participant DB as SQLite

    Op->>App: change a filter, type a search or change page
    App->>App: commitFilters / setPage, writeUrl
    App->>API: GET /api/events?instance=...&limit=50&offset=...
    API->>API: handleEvents validates parameters
    alt invalid parameter
        API-->>App: 400 {"error":"limit must be a positive integer"}
        App-->>Op: error banner with retry
    else valid
        API->>St: QueryEvents(EventFilter)
        St->>DB: SELECT COUNT(*) FROM audit_events WHERE ...
        DB-->>St: total
        St->>DB: SELECT columns ... ORDER BY occurred_at DESC, sequence_no DESC LIMIT ? OFFSET ?
        DB-->>St: one page
        St-->>API: []Event, total
        API-->>App: 200 {items, total, limit, offset}
        App->>App: clamp page when it is past the last page
        App-->>Op: EventsTable rows and pager
    end
```

- **Web.** `eventsQuery` (`web/src/App.svelte:543`) maps the UI filters to
  parameters: `instance`, `database`, `object`, trimmed `label`, `category`,
  `success` (from the outcome selector), trimmed `q`, `from`/`to` from the time
  range (`rangeBounds`, `web/src/lib/format.js:162`) and
  `limit`/`offset` (`PAGE_SIZE` 50 and `(page - 1) * 50`,
  `web/src/lib/constants.js:90`). `commitFilters`
  (`web/src/App.svelte:816`) and `setPage` (`App.svelte:920`) reset the page to 1
  or move it, write the state into the URL (`writeUrl`, `App.svelte:533`) and
  reload. A `popstate` restores the same state (`handlePopState`,
  `App.svelte:974`).
- **API.** `handleEvents` (`control-plane/internal/api/handler.go:363`) rejects
  an unknown category, a `success` other than `true`/`false`, a non-RFC3339
  `from`/`to`, a non-positive `limit` and a negative `offset` with 400 and the
  exact messages listed in [HTTP API § Events](../../api/http.md#events); `limit`
  above 500 is clamped, not rejected.
- **Store.** `eventConditions` (`control-plane/internal/store/query.go:115`)
  appends one condition per non-empty filter, so an empty filter means "all
  events". `from` is inclusive and `to` exclusive
  (`occurred_at >= ?`, `occurred_at < ?`, `query.go:167-174`). Object and
  statement are exact case-insensitive matches through the Unicode-aware
  `sql_audit_unicode_lower` function (`query.go:15-18`, `query.go:129-136`);
  `label` tests `followed_tables.label` or `inventory_columns.sensitivity_label`
  (`query.go:137-151`); `q` is a lowercased substring over six columns with
  `escapeLike` (`query.go:161-165`).
- **Ordering and page.** `QueryEvents` (`query.go:183`) counts all matches first,
  then selects `ORDER BY occurred_at DESC, sequence_no DESC LIMIT ? OFFSET ?`;
  `total` ignores limit and offset. The response `limit` is the effective
  (clamped) one, so the pager uses `events.limit || PAGE_SIZE`
  (`web/src/App.svelte:216-225`).
- **Failures.** A negative offset is already a 400 at the API; any store error
  is logged and answered `500 {"error":"internal server error"}`
  (`handler.go:432-437`). The web client aborts superseded requests and ignores
  stale responses (`loadEvents`, `web/src/App.svelte:612`); other errors become
  a retryable banner. When the requested page disappears (filters narrowed, rows
  deleted), `App.svelte:622-630` clamps the page, rewrites the URL and reloads.
- **Overview.** The audit view also calls `GET /api/overview` with `instance`,
  `database` and `from`/`to` (`overviewQuery`, `App.svelte:564`) to fill the
  category counts (`handleOverview`, `handler.go:623`). It reuses
  `eventConditions` with `scopeOnly`, so only those three filters affect the
  totals (`query.go:235-269`).

## Grouped audit list and full SQL

```mermaid
sequenceDiagram
    autonumber
    actor Op as Operator
    participant App as Web / desktop audit table
    participant API as controld /api
    participant St as store.Store
    participant DB as SQLite

    Op->>App: open the audit log (grouped view) or toggle flat
    App->>API: GET /api/events?grouped=1 (or grouped=0 for flat)
    API->>API: parseEventFilter validates grouped is 0 or 1
    alt invalid grouped
        API-->>App: 400 {"error":"grouped must be 0 or 1"}
    else valid grouped
        API->>St: QueryEventGroupsPage(EventFilter)
        St->>DB: bounded recent window matching filters (cap = min(max(5000, (offset+limit)*4), 20000), LIMIT cap+1)
        St->>St: parse cache; split-part lookup only for candidates; statementRuns collapses split runs
        St->>DB: bounded batch context around window (max(2000, 2*events) capped 20000 per instance/database and phase; up to 24h lookahead)
        St->>St: build link catalog once; link accesses, build parents/children, order groups
        St->>St: reuse catalog and raw cache for page query results
        St-->>API: groups, total, scan_capped
        API-->>App: 200 {items, total, limit, offset, scan_capped}
        App-->>Op: parent rows + expandable children (or flat rows); split mark only from split_part; notice when scan_capped
    end
    Op->>App: open an event or a child row
    App->>API: GET /api/events/{id}
    API->>St: EventParts + EventGroupForEvent + QueryResultForEvent
    St-->>API: parts (offset/length), joined_statement, group (parent/child/standalone, children)
    API-->>App: 200 eventDetailResponse
    App-->>Op: full SQL by default, Copiar SQL, truncation badge, numbered parts, group children
```

- **Request mode.** The web and desktop audit tables request
  `GET /api/events?grouped=1` (consoles page logical groups; a group never
  splits across pages). The flat-view toggle preserves the per-event listing
  (`grouped=0` or absent). Invalid `grouped` is 400 `grouped must be 0 or 1`;
  store failures remain the logged 500 `internal server error`.
- **Logical grouping.** SQL Server records one audit row per audited
  action/object access and, when batch auditing is enabled, one
  `BATCH_COMPLETED`/`RPC_COMPLETED` row per batch/RPC; it does not record one
  per subquery. `QueryEventGroups` collapses each split statement run
  (`statementRuns`) into one logical item with the joined full SQL (and
  incomplete warnings when parts are missing), and nests access events
  confidently linked to one logical batch under its `parent` row. Rows with
  `ambiguous`/`missing` links stay standalone; `session_id`/time alone never
  group rows. A hidden batch row may serve as parent when only its matched
  children match the filter, and in the list the child count reflects those
  filtered children (detail `group` lists all linked children of the batch).
- **UI behavior.** One parent row with a child-count badge expands into
  chronological children labelled as the batch's statements/actions (never
  "subqueries"); standalone rows stay single. The `⋯` marker is shown only for
  a true split statement, from API `split_part` (the desktop no longer uses a
  local occurred_at+session_id heuristic). Both consoles show a localized
  non-blocking notice when the grouped response has `scan_capped: true`
  (hidden in flat mode and when the flag is absent or false). Detail shows the
  complete SQL as the primary block by default with a **Copiar SQL** button,
  explicit truncation badge (`Truncada` / `[truncated]`), numbered parts
  (`Parte 1/N`) with byte offsets/first lines and missing-range warnings, and
  expandable children with full SQL/copy for a batch parent. Web copy uses the
  clipboard with fallback/feedback; desktop uses its clipboard pattern with
  feedback.
- **Read-time bounds.** Grouping scans a bounded recent window of matching
  events (`min(max(5000, (offset+limit)*4), 20000)`, newest first, read with
  `LIMIT cap+1` to detect truncation) instead of all filtered rows. When the
  window is truncated, `scan_capped` is true and `total` is `offset +
  len(items)`, so groups straddling the window boundary, their children and
  totals reflect only the scanned window; otherwise `scan_capped` is false and
  `total` is exact. The batch context is bounded per instance/database to the
  window range plus up to 24 hours of lookahead, with two phases of at most
  `max(2000, 2 * window events)` rows capped at 20000 each; older batches
  beyond those bounds remain unlinked (standalone). The link catalog and
  parsed raw cache are reused for query-result annotations, and split-part
  lookup is skipped when no window event is a candidate. Detail child lookup
  caps candidate access rows at 5000 per window and reloads batches with the
  same bounds; statements reconstruct at most 64 parts / 256 KiB. Legacy split
  rows without `sequence_group_id` rely on `statementRuns`. Migration 0049
  adds only indexes (no new tables or columns); flat mode keeps its indexed
  `LIMIT`/`OFFSET` query.

## Event detail

```mermaid
sequenceDiagram
    autonumber
    actor Op as Operator
    participant App as App.svelte
    participant API as controld /api
    participant St as store.Store

    Op->>App: activate an event row
    App->>API: GET /api/events/{id}
    API->>API: handleEventByID checks the id is non-empty and has no "/"
    alt empty or nested id
        API-->>App: 404 {"error":"not found"}
    else id present
        API->>St: EventByID(id)
        alt unknown id
            St-->>API: ErrEventNotFound
            API-->>App: 404 {"error":"event not found"}
        else found
            St-->>API: Event, EventParts, group context
            API-->>App: 200 eventDetailResponse (parts offsets, joined_statement, group)
            App-->>Op: EventDrawer fields, full SQL with copy, numbered parts, raw JSON
        end
    end
```

`activateRow` (`web/src/App.svelte:1041`) opens or closes the row;
`loadDetail` (`App.svelte:585`) aborts the previous detail request and guards
against out-of-order answers. `handleEventByID`
(`control-plane/internal/api/handler.go:447`) delegates to `EventByID`
(`query.go:221`), which wraps `sql.ErrNoRows` as `ErrEventNotFound`, then
attaches `SplitPartIDs`, `EventParts`, `EventGroupForEvent` and
`QueryResultForEvent`. The drawer renders every field, the complete SQL
(`joined_statement`, or the stored statement for a single non-split event) with
copy and truncation badge, numbered parts with offsets and missing/incomplete
warnings, the group context/children, and the pretty-printed `raw` payload
(`web/src/lib/EventDrawer.svelte`); a failure is shown in the drawer with a
retry (`onRetryDetail`).

## Per-instance and per-database drill-down

```mermaid
sequenceDiagram
    autonumber
    actor Op as Operator
    participant Views as InstancesTable / DatabasesView
    participant App as App.svelte
    participant API as controld /api
    participant St as store.Store

    Op->>Views: open the events of an instance or database
    Views->>App: onDrill(instanceId, databaseName)
    App->>App: drillTo resets filters, sets instance/database/object, page = 1
    App->>App: writeUrl (the filters are shareable in the URL)
    App->>API: GET /api/overview?instance=...&database=...
    API->>St: Overview(EventFilter{InstanceID, DatabaseName, From, To})
    St-->>API: total, counts per category, last event
    API-->>App: 200 overview
    App->>API: GET /api/events?instance=...&database=...&limit=50&offset=0
    API->>St: QueryEvents
    St-->>API: one page
    API-->>App: 200 {items, total, limit, offset}
    opt options are not loaded yet
        App->>API: GET /api/instances and GET /api/databases
        API->>St: ListInstances / ListDatabases
        St-->>API: rows with event_count and last_event_at
        API-->>App: 200 arrays
    end
    App-->>Op: audit log scoped to the instance or database
```

- **Entry points.** `InstancesTable` calls `onDrill(row.id, "")`
  (`web/src/lib/InstancesTable.svelte:105`) and `DatabasesView` calls
  `onDrill(row.instance_id, row.database_name)`
  (`web/src/lib/DatabasesView.svelte:535`). Alarms and the dashboard reach the
  same view with their own filters (`openRuleEvents`, `App.svelte:509`;
  `dashboardFilterAudit`, `App.svelte:706`).
- **State.** `drillTo` (`web/src/App.svelte:956`) replaces the filters with
  defaults plus `instance`, `database` and `object`, resets the page and writes
  the URL, so the scoped view is bookmarkable and survives `popstate`.
- **Views.** `GET /api/instances` serves `ListInstances`
  (`control-plane/internal/store/query.go:289`), which `LEFT JOIN`s each
  instance's event count/last event and its most recently seen agent.
  `GET /api/databases` serves `ListDatabases` (`query.go:352`), which groups
  events by `(instance_id, database_name)` and skips server-level rows
  (`database_name IS NOT NULL`). Both are loaded together by `loadOptions`
  (`App.svelte:746`).
- **Overview scoping.** With a `database` filter, `handleOverview` re-reads
  `ListDatabases` and counts only agents of instances that actually have that
  database (`handler.go:666`); with only `instance`, it counts that instance's
  agents. An unknown instance or database simply matches no events: the read
  queries do not check that it exists.
- **Failures.** Any store error in the three endpoints is a logged
  `500 {"error":"internal server error"}`; the web client reports it with a
  retry (`reportError` in `loadEvents` `App.svelte:655`, `loadOverview`
  `App.svelte:742` and `loadOptions` `App.svelte:768`).

## Exclusion rule effect on what is stored or shown

```mermaid
sequenceDiagram
    autonumber
    actor Op as Operator
    participant Noise as NoiseView.svelte
    participant API as controld /api
    participant St as store.Store
    participant CFG as ingest.FetchConfig
    participant Ag as agent-core
    participant SQL as SQL Server

    Op->>Noise: open the noise view
    Noise->>API: GET /api/exclusions/suggestions?instance&range
    API->>St: SuggestExclusions
    St-->>API: noisiest values per field, each with excluded flag
    API-->>Noise: 200 {range, total, fields}
    Op->>Noise: preview a value
    Noise->>API: POST /api/exclusions/preview {field, pattern, instance_id, range}
    API->>St: PreviewExclusion
    St-->>API: matched, total, samples
    API-->>Noise: 200 preview
    Op->>Noise: confirm
    Noise->>API: POST /api/exclusions {scope, instance_id, field, pattern}
    API->>St: CreateExclusion (validates scope, field, pattern and instance)
    St-->>API: rule
    API-->>Noise: 201 rule
    Note over Ag,CFG: next config refresh (10 s minimum, 60 s default)
    Ag->>CFG: FetchConfig(instance_id)
    CFG->>St: EffectiveExclusions(instance_id)
    St-->>CFG: enabled global + instance rules
    CFG-->>Ag: AuditConfig.exclusions
    Ag->>Ag: build_predicates: NOT (...) per rule, ANDed
    Ag->>SQL: audit query with the predicates
    SQL-->>Ag: rows, excluded events already absent
```

- **Stored versus shown.** An exclusion rule never hides an already stored
  event: `eventConditions` (`query.go:115`) does not consult
  `exclusion_rules`, so every `/api/events` response is the complete stored log.
  The rule acts upstream, so excluded events are never stored in the platform
  (SQL Server still writes them to the `.sqlaudit` files). `PreviewExclusion` (`control-plane/internal/store/exclusions.go:408`)
  is the only estimate over existing rows: it counts matching and total events
  of a range in SQL with `LIKE ... ESCAPE` and returns up to five sample values
  (`ExclusionPreviewSamples`, `exclusions.go:22`).
- **Pushing the rules.** `FetchConfig` (`control-plane/internal/ingest/ingest.go:372`)
  sends the enabled global plus enabled instance rules of
  `EffectiveExclusions` (`exclusions.go:289`). The agent refreshes them every
  `config_refresh_seconds`, clamped to at least 10 s with a 60 s default
  (`clamp_refresh`, `agent/crates/agent-core/src/exclusions.rs:42`), and turns
  them into SQL `NOT (...)` predicates (`build_predicates`, `exclusions.rs:233`)
  so matching rows are not read into the platform (`exclusions.rs:1`). They
  still remain in the `.sqlaudit` files. The agent always excludes its own
  connection application `SQL Audit Agent` (`SELF_APPLICATION`,
  `exclusions.rs:30`).
- **Failure paths.** An invalid pattern or field is
  `400` with the store's message (`invalid exclusion: ...`,
  `control-plane/internal/api/exclusions.go:91-92`); an instance-scoped rule
  for an unknown instance is `404 {"error":"instance not found"}`
  (`exclusions.go:95-96`); a bad preview range is
  `400 {"error":"range must be 24h, 7d or 30d"}` (`exclusions.go:93-94`); an
  empty PATCH is `400 {"error":"pattern, enabled or note is required"}`
  (`exclusions.go:166-167`). When the agent cannot fetch its config it keeps the
  last rules and retries after the default interval
  (`refresh_config`, `agent/crates/agent-core/src/client.rs:413-441`); rules
  with an unknown field, an empty or over-512-character pattern, or beyond 500
  rules are silently skipped by the agent (`exclusions.rs:21`, `exclusions.rs:36-37`).
- **Existing rows are not rewritten.** Disabling or deleting a rule only
  changes the next `FetchConfig`; it does not restore events that were already
  excluded, and it does not remove stored events.
