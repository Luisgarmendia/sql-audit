---
title: Inventory tracking — flows
owner: TBD
sources:
  - agent/crates/agent-core/src/sqlserver_inventory.rs
  - agent/crates/agent-core/src/client.rs
  - control-plane/internal/ingest/ingest.go
  - control-plane/internal/store/inventory.go
  - control-plane/internal/store/followed.go
  - control-plane/internal/api/tables.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/factory.go
  - control-plane/internal/factory/table_script.go
  - control-plane/internal/factory/scripts.go
  - web/src/lib/DatabasesView.svelte
  - web/src/lib/TablePanel.svelte
  - web/src/lib/constants.js
verified: 764583b
status: current
---

# Flows

## Inventory stream, ingest and store

```mermaid
sequenceDiagram
    autonumber
    participant S as SQL Server
    participant A as sqlserver_inventory
    participant R as Reporter
    participant I as ingest.Server
    participant ST as Store

    Note over R: first session, or 6 h since the last inventory
    R->>A: read_all_inventories(connection, instance_id)
    A->>S: USER_DATABASES_SQL (database_id > 4 AND state = 0)
    S-->>A: online user databases
    loop each database
        A->>S: columns_sql
        A->>S: classifications_sql (when columns exist)
        alt classification query fails
            A->>A: warn once, keep empty classification fields
        end
        A->>A: map_inventory then batch_inventory<br/>500 tables / 4 MiB, complete on the last batch
        alt the database read or batching failed
            A-->>R: DatabaseInventory with an error
            R->>R: warn, continue with the next database
        else batches ready
            R->>I: ReportInventory(stream InventoryBatch)
            alt stream rejected
                I-->>R: PermissionDenied | InvalidArgument | ResourceExhausted
                Note over ST: the previous snapshot is untouched
            else 30 s timeout or transport error
                R->>R: warn, retry on the next cycle
            else Unimplemented
                R->>R: log once, stop inventory for this cycle
            else complete stream
                I->>ST: ReplaceInventory(instance, database, tables, now)
                ST-->>I: committed
                I-->>R: ReportInventorySummary {tables, columns}
            end
        end
    end
```

- **Schedule.** The agent sends on the first session (`last_inventory` is
  `None`) and then only when `INVENTORY_INTERVAL` (6 hours) has elapsed. The
  timestamp lives in `Reporter::run`, so reconnects do not reset it
  (`agent/crates/agent-core/src/client.rs:772-778`, `client.rs:821-827`).
  `INVENTORY_TIMEOUT` (30 s) bounds the SQL connect and each `ReportInventory`
  call (`sqlserver_inventory.rs:INVENTORY_TIMEOUT`, `client.rs:report_inventory`).
- **Reading.** Only online user databases are read (`USER_DATABASES_SQL`). A
  classification failure is not fatal: it warns once and the columns keep
  empty classification fields (`warn_classification_once`). A failure for one
  database is returned in that `DatabaseInventory` and the other databases
  continue (`read_all_inventories`).
- **Batching.** At most 500 tables and 4 MiB per `InventoryBatch`; a table is
  never split. A table, or the envelope, that does not fit fails that database
  snapshot with `InventoryBatchTooLarge` and nothing for it is sent
  (`batch_inventory`).
- **Server checks.** `ReportInventory` requires a non-empty `instance_id`
  matching the certificate identity and a non-empty, unchanging
  `database_name`; no batch may follow `complete`, and the snapshot caps are
  50,000 tables and 2,000,000 columns (`control-plane/internal/ingest/ingest.go:251-356`).
  The exact rejection messages are listed in
  [the gRPC audit API](../../api/grpc-audit.md).
- **No resume.** A rejected or incomplete stream stores nothing; the next
  6-hour cycle reads and sends the whole database snapshot again
  (`ReplaceInventory` is called only after a complete stream).

## Browsing inventory in the API and UI

```mermaid
sequenceDiagram
    autonumber
    actor U as Viewer or admin
    participant W as DatabasesView.svelte
    participant P as TablePanel.svelte
    participant API as controld HTTP API
    participant ST as Store

    U->>W: open Databases
    W->>API: GET /api/inventories/databases
    API->>ST: ListInventoryDatabases
    ST-->>API: instance, database, tables, columns, updated_at
    API-->>W: 200 {"items": [...]}
    Note over W: merge with the /api/databases rows<br/>event-only databases get hasInventory = false
    U->>W: select a database
    W->>API: GET /api/inventories/tables?instance_id&database_name
    alt a parameter is missing
        API-->>W: 400 instance_id and database_name are required
    else
        API->>ST: InventoryTables + ListFollowedTablesForDatabase
        ST-->>API: tables with columns, followed summaries
        API-->>W: 200 {"items": [...], "total": n}
    end
    U->>W: expand a table
    W->>W: columns with ordinal, type, nullable, computed and classification badges
    U->>W: open a followed table
    W->>P: render the selected table
    P->>API: GET /api/followed-tables/summary?...&range=24h
    alt invalid range
        API-->>P: 400 range must be 1h, 24h, 7d, 30d or all
    else
        API->>ST: TableSummary
        ST-->>API: events, last_event_at, by_action, by_principal
        API-->>P: 200 summary
    end
```

- `DatabasesView.svelte` keys rows by `instance_id` and `database_name` and
  merges the inventory list with the event database list
  (`mergedRows`, `web/src/lib/DatabasesView.svelte`). A database known only
  from events is shown with `hasInventory = false` and the UI text
  `not in inventory`.
- Every request is a `GET` under an `accessReadOnly` route, so both `viewer`
  and `admin` may call it (`control-plane/internal/api/handler.go:198-201`).
  The route and response reference is
  [the HTTP API](../../api/http.md).
- Requests are superseded with `AbortController` and a sequence number
  (`inventorySeq`, `tablesSeq`, `loadInventory`, `loadTables`); a failed list
  shows an error banner with a Retry button, and a database with no
  inventory shows the `hasInventory = false` empty state instead of an error.
- The summary range buttons come from `PREVIEW_RANGES`
  (`1h`, `24h`, `7d`, `30d`, `all`, `web/src/lib/constants.js:74`); `TablePanel`
  defaults to `24h` (`range = $state("24h")`).

## Following a table

```mermaid
sequenceDiagram
    autonumber
    actor U as Admin
    participant W as DatabasesView.svelte
    participant API as api/tables.go
    participant ST as Store

    U->>W: Follow or edit a table
    W->>API: POST /api/followed-tables {four names, actions, label}
    alt a key field is missing
        API-->>W: 400 instance_id, database_name, schema_name and table_name are required
    else empty or unknown action
        API-->>W: 400 invalid action
    else label over 64 code points
        API-->>W: 400 label must be at most 64 characters
    else table not in inventory
        API-->>W: 404 table not found in inventory
    else
        API->>ST: UpsertFollowedTable (ON CONFLICT keeps created_at)
        ST-->>API: FollowedTable with coverage
        API-->>W: 200 followed row
        W->>API: GET /api/inventories/tables (refresh, preserve list)
    end
    U->>W: Unfollow
    W->>API: DELETE /api/followed-tables?four names
    alt no row
        API-->>W: 404 followed table not found
    else
        API->>ST: DeleteFollowedTable
        API-->>W: 200 {"deleted": true}
    end
    Note over U,API: a viewer gets 403 forbidden for POST and DELETE
```

- `handleCreateFollowedTable` trims the label and validates it by Unicode code
  points, normalizes the actions through `store.NormalizeFollowedActions`, and
  checks the table with `InventoryTableExists` before the upsert
  (`control-plane/internal/api/tables.go:231-276`).
- The upsert preserves `created_at` (`ON CONFLICT` updates only `actions`,
  `label`, `updated_at`, `control-plane/internal/store/followed.go:114-166`),
  so editing actions or label does not reset coverage.
- `POST` and `DELETE` are admin-only although the route is `accessReadOnly`:
  the viewer predicate accepts `GET` only (`control-plane/internal/api/auth.go:49`).
  A rejected request changes no row; the API tests assert the stored row keeps
  its label, actions and `updated_at` (`control-plane/internal/api/tables_test.go`).
- The form defaults to all four actions when the table is not followed yet and
  to the stored actions when it is (`openFollowForm`).

## Generating the table audit script

```mermaid
sequenceDiagram
    autonumber
    actor U as Admin
    participant W as DatabasesView.svelte
    participant API as api/tables.go
    participant F as factory
    participant ST as Store
    participant SQL as SQL Server

    U->>W: Download script for the selected database
    W->>API: GET /api/followed-tables/script?instance_id&database_name
    API->>ST: ListFollowedTablesForDatabase
    alt no followed tables
        API-->>W: 404 no followed tables
    else
        API->>ST: GetInstance
        alt instance missing
            API-->>W: 404 instance not found
        end
        API->>F: GenerateTableAuditScript(instance, database, targets, now)
        alt validation error
            F-->>API: ValidationError
            API-->>W: 400 <validation message>
        else
            F-->>API: T-SQL
            API-->>W: 200 text/plain; charset=utf-8, Cache-Control no-store
        end
    end
    W->>W: download the blob
    U->>SQL: run the script
    SQL->>SQL: USE [database]; DB_ID mismatch THROW 50003
    SQL->>SQL: @audit_guid from sys.server_audits SqlAuditPlatform; NULL THROW 50004
    SQL->>SQL: sqlaudit_tables bound to another audit THROW 50005
    SQL->>SQL: OBJECT_ID for every wanted table; missing THROW 50006
    alt no specification bound to the audit
        SQL->>SQL: CREATE DATABASE AUDIT SPECIFICATION [sqlaudit_tables]<br/>FOR SERVER AUDIT [SqlAuditPlatform] ... WITH (STATE = ON)
    else specification exists
        SQL->>SQL: build one additive ALTER for the missing actions
        SQL->>SQL: pause if enabled, ALTER, re-enable
        SQL->>SQL: on error re-enable then THROW
    end
```

- `handleFollowedTablesScript` is admin-only (`accessAdmin`,
  `control-plane/internal/api/handler.go:202`). It requires `instance_id` and
  `database_name` (400), answers 404 `no followed tables` or 404
  `instance not found`, and returns the script as `text/plain; charset=utf-8`
  with `Cache-Control: no-store` (`tables.go:339-387`).
- `GenerateTableAuditScript` validates the database, schema and table names
  with `checkIdentifier` (non-empty, at most 128 bytes, no control characters,
  no `]`) and the actions against `SELECT`, `INSERT`, `UPDATE`, `DELETE`; an
  empty table list is `at least one followed table is required`
  (`control-plane/internal/factory/table_script.go:59-110`).
- The script is **additive**: removing a follow or an action never removes a
  SQL Server rule (header comment, `table_script.go`). It inserts wanted
  `(schema, table, action)` rows into `@wanted` in chunks of 1,000, the SQL
  Server limit for one `INSERT ... VALUES`.
- It targets the database audit specification bound to the server audit
  `SqlAuditPlatform`, whatever its name: when `sqlaudit_tables` exists but is
  not bound to this audit the script throws, and when a specification is
  already bound (including `SqlAuditPlatform_DB` from the `database-spec`
  script) it adds to that one instead of creating `sqlaudit_tables`
  (`control-plane/internal/factory/table_script.go:tableSpecName`,
  `control-plane/internal/factory/scripts.go:dbSpecName`).
  > Inferred: the lookup `SELECT @spec_id = ..., @spec_name = ... FROM
  > sys.database_audit_specifications WHERE audit_guid = @audit_guid` has no
  > `TOP` or `ORDER BY`; if several specifications were bound to the same
  > audit, T-SQL would assign from each row and keep the last one, so which
  > specification is reused would not be deterministic.
- The `server-audit` script must have created and enabled `SqlAuditPlatform`
  first; the instance script catalog is served by
  `GET /api/instances/{id}/scripts` and
  `GET /api/instances/{id}/scripts/{name}` (`control-plane/internal/api/factory.go:handleScripts`),
  documented in [the HTTP API](../../api/http.md).
- The guards run in the same batch as the audit changes, so a failed `USE`
  cannot be followed by DDL (`TestTableAuditScriptProtectsTargetAndReusesBoundSpec`,
  `control-plane/internal/factory/scripts_test.go`). Exact `THROW` messages:
  `Cannot use the requested database. No audit changes made.` (50003),
  `Server audit is missing or not visible. Check the server-audit script and permissions.`
  (50004), `The requested specification name is bound to another server audit.`
  (50005), `Followed tables are missing or not visible. No audit changes made.`
  (50006).
