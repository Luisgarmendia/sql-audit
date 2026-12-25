---
title: Inventory tracking
owner: TBD
sources:
  - proto/audit/v1/audit.proto
  - agent/crates/agent-core/src/sqlserver_inventory.rs
  - agent/crates/agent-core/src/client.rs
  - control-plane/internal/ingest/ingest.go
  - control-plane/internal/store/inventory.go
  - control-plane/internal/store/followed.go
  - control-plane/internal/store/query.go
  - control-plane/internal/store/dashboard.go
  - control-plane/internal/store/store.go
  - control-plane/internal/store/migrations/0011_inventory.sql
  - control-plane/internal/store/migrations/0012_followed_tables.sql
  - control-plane/internal/store/migrations/0037_followed_object_type.sql
  - control-plane/internal/api/tables.go
  - control-plane/internal/factory/scripts.go
  - web/src/lib/DatabasesView.svelte
  - web/src/lib/TablePanel.svelte
verified: 764583b
status: current
---

# Inventory tracking

Inventory tracking is the SQL Server catalog picture the platform keeps for
each agent instance, and the operator workflow built on it: browse databases,
tables and columns, follow a table or a stored procedure, and watch the event
coverage built from the general SQL Server audit. The agent is the only reader
of SQL Server (`agent/crates/agent-core/src/sqlserver_inventory.rs:read_all_inventories`);
`controld` stores and serves the snapshot
(`control-plane/internal/store/inventory.go`).

## What it does

- **Reads** the inventory of every online user database: `USER_DATABASES_SQL`
  selects `database_id > 4 AND state = 0`, then `columns_sql` reads
  `sys.tables`, `sys.schemas`, `sys.columns` and `sys.types`, and
  `classifications_sql` reads `sys.sensitivity_classifications WHERE [class] = 1`
  (`agent/crates/agent-core/src/sqlserver_inventory.rs`). A failed
  classification query is logged once and the snapshot is sent with empty
  classification fields (`warn_classification_once`).
- **Maps and batches**: `map_inventory` groups rows by schema and table, joins
  classifications by `(object_id, column_id)` and orders columns by ordinal
  then name; `batch_inventory` caps a message at 500 tables and 4 MiB, never
  splits a table and marks only the last batch `complete`
  (`INVENTORY_BATCH_TABLES`, `INVENTORY_BATCH_BYTES`).
- **Classified access alerts**: the `classified` recommended alarm template
  (`classified: true`) depends on this inventory: it counts events on a table
  whose inventory columns have a native sensitivity label or a followed table
  with a platform label, never guesses without inventory, and reports the
  missing `dml` category as a coverage gap in the recommended list. The web
  recommended list groups it under "Datos y estructura" and activates it with no
  inputs.
- **Streams and stores** every 6 hours (`INVENTORY_INTERVAL`):
  `Reporter::report_inventory` calls the gRPC `ReportInventory` stream
  (`agent/crates/agent-core/src/client.rs:448`), and
  `ingest.Server.ReportInventory` accumulates one database snapshot and calls
  `Store.ReplaceInventory` only when the stream ended with a `complete` batch
  (`control-plane/internal/ingest/ingest.go:251`). Any error leaves the
  previous snapshot untouched.
- **Browses**: `GET /api/inventories/databases` returns one row per stored
  database with table and column counts (`ListInventoryDatabases`), and
  `GET /api/inventories/tables?instance_id=<id>&database_name=<name>` returns the
  tables with their columns and followed-table summary (`InventoryTables` plus
  `ListFollowedTablesForDatabase`). `DatabasesView.svelte` merges the inventory
  list with databases seen only in audit events, groups the rows by instance
  (`groupDatabaseRows` in `inventoryView.js`; all groups expanded by default,
  click/Enter/Space toggles them), keeps the toolbar search and state filter
  across groups, and opens the database detail inline under its row. The detail
  has the tables list (search and follow filter, no action checkboxes), the
  per-database "Registrar filas y duración" toggle (GET/PUT `/api/row-counts`,
  admin only, off by default) with its cost warning, pending "falta ejecutar el
  script" state with "Descargar script para el DBA" (GET
  `/api/row-counts/script`, instructions, DBA note that the SQL group stays
  after disabling) or the last batch time once active, the followed objects chip count on the database row, a "Procedimientos
  seguidos" section (`FollowedProcedure.svelte`: executions in 24 h from
  `/api/followed-tables/summary` where action is `EXECUTE`, last activity
  (summary `last_event_at` covers any action of the object), accounts, hourly
  bars and latest executions from `/api/events`, buttons "Ver
  todos los eventos" and "Dejar de seguir"), and the "Seguir un procedimiento"
  form (schema default `dbo`, procedure name, `object_type=procedure`). The
  followed list comes from `GET /api/followed-tables`; categories and agent state
  come from the existing `GET /api/instances` snapshot passed into
  `DatabasesView` (`instances` prop; `categories`, `agent_status`,
  `agent_last_seen_at`). `TablePanel.svelte` shows a followed table's event
  summary.
- **Follows** an object as a platform bookmark: `POST /api/followed-tables`
  upserts `followed_tables` with `object_type` `table` (default) or
  `procedure`; `DELETE` removes it. A followed table must exist in the stored
  inventory (404 `table not found in inventory`); a followed procedure
  (`schema.name`) only needs valid identifiers and no inventory row. `actions`
  is accepted for compatibility but ignored and no longer required; the column
  stays for rows created before v0.1.47. Each followed object carries an
  optional label and a derived coverage status (`pending` or `covered`), last
  event time and event count since it was followed
  (`control-plane/internal/store/followed.go`).
- **Events come from the general server audit.** Following writes nothing to
  SQL Server (no database audit specification, no per-table setup). Coverage
  and the summary count every stored event of that instance, database and
  object whose `object_name` matches `schema.object` (case-insensitive,
  `followedTableCoverageSelect` in `followed.go`): for a table SELECT, INSERT,
  UPDATE, DELETE, ALTER_TABLE, DROP_TABLE, CREATE_TABLE and any other action;
  for a procedure mainly EXECUTE plus any other event on it.
- **Categories.** DML (`SELECT`, `INSERT`, `UPDATE`, `DELETE`) and procedure
  `EXECUTE` come from `SCHEMA_OBJECT_ACCESS_GROUP` when the instance's `dml`
  category is configured; DDL on the table (`ALTER_TABLE`, `DROP_TABLE`,
  `CREATE_TABLE`, index and statistics DDL) comes from
  `SCHEMA_OBJECT_CHANGE_GROUP` when `ddl` is configured
  (`docs/features/instances-and-certificates/flows.md`). Without `dml` the
  view only shows DML/EXECUTE events if the instance audits them by another
  route, and the UI shows a notice naming the missing category (`dml` or
  `ddl`). `DatabasesView` reads the instance categories from `GET /api/instances`
  (the `instances` prop from `App.svelte`), shows the audited-category chips in
  the database detail and names any missing `dml`/`ddl` in the general-audit
  notice. When the instance snapshot is unavailable it shows the general-audit
  note without a missing-category claim.
- **Official limits** (Microsoft SQL Server Audit Action Groups and Actions
  and the live SQL Server 2022 check of the v0.1.47 work: general audit with
  `ddl`+`dml`, no database specifications): a server audit specification records
  schema access for every database, and per-table filtering is not possible at
  the spec level. `SELECT`/`INSERT`/`UPDATE`/`DELETE`, `ALTER`/`DROP TABLE`,
  `CREATE INDEX`, `ALTER INDEX` and `UPDATE STATISTICS` arrive with
  `object_name = schema.table`; index statements are recorded as DDL
  `ALTER_TABLE` on the table and the index name only appears in the statement.
  `TRUNCATE TABLE` is not listed as an audit action and produces no `TRUNCATE`
  event: the probe saw DDL `ALTER_TABLE` on the table (`success` true) plus DML
  `DELETE` on the table. `EXEC proc` arrives as DML `EXECUTE` on
  `schema.proc`; accesses made inside a procedure or view are also recorded as
  `SELECT` on the underlying table. Statements that fail before execution
  (for example a missing object or index) produce no event, and a runtime
  failure inside a procedure is recorded with `success = true` because the flag
  reflects the permission check, not the statement outcome. `sp_rename` adds
  `EXECUTE sys.sp_rename` in `master` plus internal catalog noise where the
  table may appear only in the statement, so it may not match the followed
  object's `schema.table` name.

Use cases, one line each:

- A DBA checks which databases, tables and classified columns an agent sees.
- An operator follows the tables and procedures that matter and reads their
  event coverage.
- A viewer searches events by a followed label or a native sensitivity label,
  because both are exposed through the `label` event filter
  (`control-plane/internal/store/query.go:EventFilter`).

Who uses it:

| Actor | What it does | Where |
|---|---|---|
| Agent (`agent-core`) | Reads SQL Server catalogs read-only and streams snapshots | `agent/crates/agent-core/src/sqlserver_inventory.rs`, `agent/crates/agent-core/src/client.rs:report_inventory` |
| `controld` ingest | Authenticates the agent, caps one snapshot and stores it transactionally | `control-plane/internal/ingest/ingest.go:ReportInventory` |
| Viewer | Browses inventory, followed tables and procedures, and their event summaries | `web/src/lib/DatabasesView.svelte`, `web/src/lib/TablePanel.svelte` |
| Admin | Follows or unfollows a table or stored procedure (platform bookmark) | `control-plane/internal/api/tables.go` |
| SQL Server | Produces the events through the general server audit | `control-plane/internal/factory/scripts.go` (`server-audit`, `server-spec`) |

## Every database is listed

After each inventory cycle the agent sends `ReportDatabases` with every row of
`sys.databases` and one state per database: `read`, `no_permission` (cannot enter it,
permission error, or no visible table without `VIEW DEFINITION`), `offline` (not in the
`ONLINE` state), `system` (`database_id <= 4`, never read) or `error`. No SQL Server
error text is sent. `controld` replaces `database_status` for the instance.

- A database that becomes unreadable sends no snapshot, so its last one stays.
- A dropped database is the one missing from the latest list: it stops being listed.
  Its snapshot rows are kept and reappear if the name comes back.
- A login without `VIEW ANY DATABASE` (granted to `public` by default) does not see
  other databases in `sys.databases`; they are then not listed.
- What to do: `no_permission`: run the `agent-permissions` script; `offline`: bring the
  database online; `error`: see the agent log.

## Components (C4 level 3)

```mermaid
flowchart TB
    subgraph sqlhost["SQL Server host"]
        sql[["SQL Server<br/>sys.databases, sys.tables, sys.columns,<br/>sys.sensitivity_classifications"]]
        aud[["Server audit SqlAuditPlatform<br/>general audit (server-spec groups)"]]
    end
    subgraph agent["Agent process (agent-core)"]
        inv["sqlserver_inventory<br/>read_all_inventories · map_inventory · batch_inventory"]
        rep["Reporter<br/>report_inventory"]
    end
    subgraph cp["controld"]
        ing["ingest.Server<br/>ReportInventory"]
        st[("Store (SQLite)<br/>inventory_tables · inventory_columns<br/>followed_tables · audit_events")]
        api["api/tables.go<br/>inventory and followed handlers"]
    end
    subgraph web["Web SPA"]
        dbv["DatabasesView.svelte<br/>DatabasesTable · FollowedProcedure"]
        panel["TablePanel.svelte"]
    end
    sql -->|"read-only queries"| inv
    inv --> rep
    rep -->|"gRPC ReportInventory<br/>stream InventoryBatch"| ing
    ing -->|"ReplaceInventory only on complete"| st
    aud -->|"events ingested by the agent"| st
    dbv -->|"GET inventories, followed list<br/>POST/DELETE followed objects"| api
    dbv -->|"GET followed-tables/summary<br/>GET events (procedures)"| api
    panel -->|"GET followed-tables/summary"| api
    api --> st
```

| Component | Responsibility | Code |
|---|---|---|
| Inventory reader | Enumerate online user databases, read columns and native classifications, return one result per database | `agent/crates/agent-core/src/sqlserver_inventory.rs:read_all_inventories` |
| Mapper and batcher | Group columns into tables, join classifications, encode batches within 500 tables and 4 MiB | `sqlserver_inventory.rs:map_inventory`, `sqlserver_inventory.rs:batch_inventory` |
| Inventory scheduler | Send a snapshot on the first session and every 6 hours, with a 30 s connect and RPC timeout | `agent/crates/agent-core/src/client.rs:448`, `client.rs:821` |
| gRPC handler | Validate identity and stream shape, enforce snapshot caps, replace the stored snapshot | `control-plane/internal/ingest/ingest.go:ReportInventory` |
| Inventory store | Transactional per-database replacement, counts, table/column listing | `control-plane/internal/store/inventory.go:ReplaceInventory`, `inventory.go:ListInventoryDatabases`, `inventory.go:InventoryTables` |
| Followed-object store | Object kind (table/procedure), optional action normalization, upsert/delete, coverage join, range summary | `control-plane/internal/store/followed.go:NormalizeFollowedActions`, `followed.go:UpsertFollowedTable`, `followed.go:TableSummary` |
| HTTP handlers | JSON/query validation, response shaping, inventory check for tables | `control-plane/internal/api/tables.go:handleInventoryDatabases`, `tables.go:handleFollowedTables` |
| Instance script catalog | Server audit and server specification scripts (general audit; no table script) | `control-plane/internal/factory/scripts.go:GenerateScript` |
| `DatabasesView.svelte` | Merge inventory and event databases, group by instance, inline database detail, tables and followed procedures, row-counts toggle and DBA script, follow/edit/unfollow, categories notice | `web/src/lib/DatabasesView.svelte` |
| `DatabasesTable.svelte` | Group header rows with agent state, database rows with followed chip, inline detail row | `web/src/lib/DatabasesTable.svelte` |
| `FollowedProcedure.svelte` | Followed procedure executions in 24 h, hourly bars, latest executions, view-events and unfollow buttons | `web/src/lib/FollowedProcedure.svelte` |
| `inventoryView.js` | Grouping, followed counters, missing-category notice, follow payloads and hourly buckets | `web/src/lib/inventoryView.js` |
| `TablePanel.svelte` | Coverage badge, range selector, per-action and per-principal summary | `web/src/lib/TablePanel.svelte` |

## Depends on / used by

- **Depends on SQL Server** through the agent: read-only catalog queries over
  the agent's `SqlConnection`, on SQL Server 2016 or later as the generated
  scripts state (`control-plane/internal/factory/scripts.go:header`). The
  agent uses Windows or SQL authentication exactly as the audit-ingestion
  pipeline does ([audit ingestion](../audit-ingestion/README.md)).
- **Depends on the mTLS gRPC contract** `ReportInventory`
  (`proto/audit/v1/audit.proto:153`), documented with its error codes in
  [the gRPC audit API](../../api/grpc-audit.md).
- **Depends on the embedded SQLite store** (`modernc.org/sqlite`) for
  `inventory_tables`, `inventory_columns` and `followed_tables`
  (`control-plane/internal/store/store.go`, migrations 0011, 0012 and 0037).
- **Used by the audit log** through the `label` filter, which matches a
  followed table's label or an inventory column's native sensitivity label
  (`control-plane/internal/store/query.go:EventFilter`), and by the dashboard
  list `instances_without_inventory`
  (`control-plane/internal/store/dashboard.go:650`).
- **Used by storage and retention**: pruning `audit_events` also changes the
  derived coverage of a followed table (see [states](states.md)). Retention is
  owned by `docs/features/storage-and-retention/` (planned).
- **Uses the internal CA only indirectly**: the agent certificate that
  authenticates `ReportInventory` is issued and checked by the same machinery
  as every other agent RPC, documented in [auth](../../security/auth.md) and
  [containers](../../architecture/c4-containers.md).

## Documents

- [Data](data.md): the stored tables, read models and the rules that keep them
  consistent.
- [Flows](flows.md): inventory stream and ingest, browsing, following tables
  and procedures and where the events come from, with their failure paths.
- [States](states.md): the derived `pending`/`covered` coverage lifecycle of a
  followed table. Inventory itself has no stored lifecycle: a database either
  has one complete snapshot or none, replaced atomically
  (`control-plane/internal/store/inventory.go:ReplaceInventory`).

## Open questions

- Owner of this document: TBD (owner: repository maintainer).
- An empty inventory snapshot deletes every row for that database
  (`ReplaceInventory` with no tables), so the database disappears from
  `GET /api/inventories/databases` instead of showing zero tables with a fresh
  `updated_at` (`ListInventoryDatabases` groups existing rows). Is the
  disappearance intended? TBD (owner: product).
- `actions` is kept only for compatibility with rows created before
  v0.1.47: it is accepted and ignored, no longer required, and no query reads
  it for coverage or the summary (`followedTableCoverageSelect` has no action
  predicate).
- `followed_tables` has no foreign key to the inventory and
  `ReplaceInventory` does not touch it, so a table can stay followed after the
  inventory stops listing it (migrations 0011, 0012 and 0037 declare no
  `REFERENCES`). Procedures are never checked against the inventory. Should a
  followed table be removed when its table leaves the inventory? TBD (owner:
  product).

## See also

[Data](data.md) · [Flows](flows.md) · [States](states.md) ·
[HTTP API](../../api/http.md) · [gRPC audit API](../../api/grpc-audit.md) ·
[Containers](../../architecture/c4-containers.md) ·
[Data classification](../../security/data-classification.md) ·
[Audit log](../audit-log/README.md) · [Audit ingestion](../audit-ingestion/README.md) ·
[Configuration](../../operations/config.md) · [Errors](../../operations/errors.md)
