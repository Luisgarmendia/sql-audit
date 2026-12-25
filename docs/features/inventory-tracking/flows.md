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

## Following a table or procedure

```mermaid
sequenceDiagram
    autonumber
    actor U as Admin
    participant W as DatabasesView.svelte
    participant API as api/tables.go
    participant ST as Store

    U->>W: Follow or edit a table or procedure
    W->>API: POST /api/followed-tables {four names, object_type?, label?}
    alt a key field is missing
        API-->>W: 400 instance_id, database_name, schema_name and table_name are required
    else object_type is neither table nor procedure
        API-->>W: 400 object_type must be table or procedure
    else label over 64 code points
        API-->>W: 400 label must be at most 64 characters
    else invalid identifier on a procedure (empty, >128 bytes, control char or ])
        API-->>W: 400 <field> ...
    else table not in inventory (object_type=table)
        API-->>W: 404 table not found in inventory
    else
        API->>ST: UpsertFollowedTable (ON CONFLICT keeps created_at)
        ST-->>API: FollowedTable with coverage
        API-->>W: 200 followed row with object_type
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
  points, defaults `object_type` to `table`, rejects any other kind, validates
  `database_name`, `schema_name` and `table_name` as identifiers for procedures
  and checks the table with `InventoryTableExists` only when
  `object_type = table` (`control-plane/internal/api/tables.go:264`).
- `actions` is accepted for compatibility, ignored and not required: it no
  longer drives any SQL Server audit. The store keeps the `actions` column for
  rows created before v0.1.47; an update without actions keeps the stored
  ones.
- The upsert preserves `created_at` (`ON CONFLICT` updates `object_type`,
  `label`, `updated_at` and `actions` only when provided,
  `control-plane/internal/store/followed.go:UpsertFollowedTable`), so editing a
  follow does not reset coverage.
- `POST` and `DELETE` are admin-only although the route is `accessReadOnly`:
  the viewer predicate accepts `GET` only (`control-plane/internal/api/auth.go:49`).
  A rejected request changes no row; the API tests assert the stored row keeps
  its label, kind and `updated_at` (`control-plane/internal/api/tables_test.go`).
- Following writes nothing to SQL Server: there is no per-table database audit
  specification and no `GET /api/followed-tables/script` route (it answers 404
  `not found`).

## Where the events come from

Following an object is a platform bookmark: no DATABASE AUDIT SPECIFICATION is
created and no per-table setup runs. Coverage and the summary count the stored
events of the instance's general server audit:

- The server audit `SqlAuditPlatform` is created by the `server-audit` script
  and the instance's `server-spec` script adds the action groups of its
  categories (`docs/features/instances-and-certificates/flows.md`).
- DML (`SELECT`, `INSERT`, `UPDATE`, `DELETE`) and procedure `EXECUTE` come from
  `SCHEMA_OBJECT_ACCESS_GROUP`, which is in the `dml` category; DDL on the table
  (`CREATE_TABLE`, `ALTER_TABLE`, `DROP_TABLE`, index and statistics DDL) comes
  from `SCHEMA_OBJECT_CHANGE_GROUP`, which is in the `ddl` category.
- Without the `dml` category in the instance configuration, DML and `EXECUTE`
  are only visible when the instance audits them by another route; the UI shows
  a notice naming the missing category (`dml` or `ddl`). `GET
  /api/followed-tables/summary` still counts every stored event whose
  `object_name` matches `schema.object`.
- **Official limits** (Microsoft Learn, SQL Server Audit Action Groups and
  Actions, and the SQL Server 2022 live check of v0.1.47): a server audit
  specification records schema access in every database and cannot filter by
  table; `TRUNCATE TABLE` is not listed as an audit action; index and
  statistics DDL may be reported with the index or statistics object instead of
  the table, so those events may not match the table's `schema.table` object
  name.
