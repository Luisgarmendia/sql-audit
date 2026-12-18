---
title: Inventory tracking — data model
owner: TBD
sources:
  - proto/audit/v1/audit.proto
  - agent/crates/agent-core/src/sqlserver_inventory.rs
  - control-plane/internal/ingest/ingest.go
  - control-plane/internal/store/inventory.go
  - control-plane/internal/store/followed.go
  - control-plane/internal/store/query.go
  - control-plane/internal/store/store.go
  - control-plane/internal/store/migrations/0011_inventory.sql
  - control-plane/internal/store/migrations/0012_followed_tables.sql
verified: 764583b
status: current
---

# Data model

Inventory tracking owns three SQLite tables and their Go read models. The wire
messages that carry the same data are `InventoryBatch`, `InventoryTable`,
`InventoryColumn` and `ReportInventorySummary`
(`proto/audit/v1/audit.proto:67-98`); their field numbers and the
`ReportInventory` error codes belong to [the gRPC audit API](../../api/grpc-audit.md).
This document records the stored shape and the rules that keep it consistent.

```mermaid
erDiagram
    inventory_tables ||--o{ inventory_columns : "same instance/database/schema/table"
    inventory_tables |o..o| followed_tables : "same four-name key, no FK"
    inventory_tables {
        TEXT instance_id PK
        TEXT database_name PK
        TEXT schema_name PK
        TEXT table_name PK
        TEXT updated_at
    }
    inventory_columns {
        TEXT instance_id PK
        TEXT database_name PK
        TEXT schema_name PK
        TEXT table_name PK
        TEXT column_name PK
        INTEGER ordinal
        TEXT data_type
        INTEGER nullable
        INTEGER is_computed
        TEXT sensitivity_label
        TEXT sensitivity_information_type
        TEXT sensitivity_rank
    }
    followed_tables {
        TEXT instance_id PK
        TEXT database_name PK
        TEXT schema_name PK
        TEXT table_name PK
        TEXT actions
        TEXT label
        TEXT created_at
        TEXT updated_at
    }
```

The two relationships are logical, not declared: neither migration has a
`FOREIGN KEY` or `REFERENCES` clause (`0011_inventory.sql`, `0012_followed_tables.sql`).

## Go read models

| Model | Fields | Produced by |
|---|---|---|
| `store.InventoryTable` | `SchemaName`, `TableName`, `Columns []InventoryColumn` | `InventoryTables`, `ReplaceInventory` |
| `store.InventoryColumn` | `Name`, `Ordinal`, `DataType`, `Nullable`, `IsComputed`, `SensitivityLabel`, `SensitivityInformationType`, `SensitivityRank` | `InventoryTables`, `ReplaceInventory` |
| `store.InventoryDatabase` | `InstanceID`, `DatabaseName`, `Tables`, `Columns`, `UpdatedAt` | `ListInventoryDatabases` |
| `store.FollowedTable` | the `followed_tables` columns plus derived `Status`, `LastEventAt`, `EventsSinceFollowed` | `UpsertFollowedTable`, `ListFollowedTables`, `ListFollowedTablesForDatabase` |
| `store.TableEventSummary` | `Range`, `Events`, `LastEventAt`, `ByAction []TableActionCount`, `ByPrincipal []TablePrincipalCount` | `TableSummary` |

`store.InventoryTable` and `store.InventoryColumn`
(`control-plane/internal/store/inventory.go:10-28`) mirror the proto messages
one to one; `ReportInventory` copies every field across
(`control-plane/internal/ingest/ingest.go:313-332`). `InventoryDatabase` is not
stored: it is a grouped projection of `inventory_tables` and
`inventory_columns` (`inventory.go:88-127`).

## `inventory_tables`

Created by migration 0011 (`control-plane/internal/store/migrations/0011_inventory.sql:3-10`).
One row per table of the latest accepted snapshot.

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `instance_id` | `TEXT` PK | Agent instance that reported the snapshot | Non-empty; must equal the client-certificate identity (`control-plane/internal/ingest/tls.go:checkClaim`) | `Store.ReplaceInventory` from `ReportInventory` |
| `database_name` | `TEXT` PK | Database of the snapshot | Non-empty; an online user database (`database_id > 4 AND state = 0`) | `ReplaceInventory` |
| `schema_name` | `TEXT` PK | Schema of the table | From `sys.schemas.name`; no server-side non-empty check | `ReplaceInventory` |
| `table_name` | `TEXT` PK | Table name | From `sys.tables.name`; no server-side non-empty check | `ReplaceInventory` |
| `updated_at` | `TEXT` | Snapshot time, same for every row of one replacement | UTC `timeLayout` `2006-01-02T15:04:05.000000000Z` (`control-plane/internal/store/store.go:16`) | `ReplaceInventory` (`updatedAt.UTC().Format`) |

`ListInventoryDatabases` returns `MAX(updated_at)` per instance and database,
so `InventoryDatabase.UpdatedAt` is the newest row of that database
(`inventory.go:98-127`).

## `inventory_columns`

Created by migration 0011 (`0011_inventory.sql:12-26`). One row per column of
an inventory table.

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `instance_id` | `TEXT` PK | Instance of the parent table | Non-empty | `ReplaceInventory` |
| `database_name` | `TEXT` PK | Database of the parent table | Non-empty | `ReplaceInventory` |
| `schema_name` | `TEXT` PK | Schema of the parent table | Same value as the table row | `ReplaceInventory` |
| `table_name` | `TEXT` PK | Parent table | Same value as the table row | `ReplaceInventory` |
| `column_name` | `TEXT` PK | Column name | From `sys.columns.name` | `ReplaceInventory` |
| `ordinal` | `INTEGER` | Position in the table | SQL Server `column_id`, 1-based; exposed as `int32` `ordinal` on the wire | `ReplaceInventory` |
| `data_type` | `TEXT` | SQL data type name | From `sys.types.name` joined on `user_type_id` | `ReplaceInventory` |
| `nullable` | `INTEGER` | Column accepts NULL; stored as 0 or 1, exposed as `bool` | `CHECK (nullable IN (0, 1))` | `ReplaceInventory` from `sys.columns.is_nullable` |
| `is_computed` | `INTEGER` | Computed column; stored as 0 or 1, exposed as `bool` | `CHECK (is_computed IN (0, 1))` | `ReplaceInventory` from `sys.columns.is_computed` |
| `sensitivity_label` | `TEXT` | Native classification label | `DEFAULT ''`; trimmed, empty when absent or when the classification query failed | `ReplaceInventory` from `sys.sensitivity_classifications.label` |
| `sensitivity_information_type` | `TEXT` | Native information type | `DEFAULT ''`; trimmed, empty when absent | `ReplaceInventory` from `sys.sensitivity_classifications.information_type` |
| `sensitivity_rank` | `TEXT` | Native sensitivity rank | `DEFAULT ''`; SQL Server reports it as text (`CAST([rank] AS nvarchar(16))`) | `ReplaceInventory` from `sys.sensitivity_classifications.rank` |

Classification fields are joined to a column by `(object_id, column_id)` and
cleaned by `clean_opt` (`agent/crates/agent-core/src/sqlserver_inventory.rs:map_inventory`).

## `followed_tables`

Created by migration 0012 (`control-plane/internal/store/migrations/0012_followed_tables.sql:3-13`).
One row per table an operator follows for audit.

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `instance_id` | `TEXT` PK | Instance of the table | Non-empty (`UpsertFollowedTable` rejects an empty key) | `Store.UpsertFollowedTable` |
| `database_name` | `TEXT` PK | Database of the table | Non-empty | `UpsertFollowedTable` |
| `schema_name` | `TEXT` PK | Schema of the table | Non-empty | `UpsertFollowedTable` |
| `table_name` | `TEXT` PK | Table name | Non-empty | `UpsertFollowedTable` |
| `actions` | `TEXT` | Actions to audit | Uppercase, sorted, comma-separated, non-empty subset of `SELECT`, `INSERT`, `UPDATE`, `DELETE` (`NormalizeFollowedActions`) | `UpsertFollowedTable`, after `api.handleCreateFollowedTable` |
| `label` | `TEXT` | Operator label, also searchable in the event log | `DEFAULT ''`; the API trims it and rejects more than 64 Unicode code points (`maxFollowedLabelRunes`); the store itself has no length check | `UpsertFollowedTable` |
| `created_at` | `TEXT` | When the table was first followed; the coverage baseline | UTC `timeLayout`; set on insert and preserved by later upserts (`ON CONFLICT ... DO UPDATE` omits it) | `UpsertFollowedTable` |
| `updated_at` | `TEXT` | Last change to actions or label | UTC `timeLayout`; defaults to now when zero | `UpsertFollowedTable` |

`actions` is normalized in `NormalizeFollowedActions`
(`control-plane/internal/store/followed.go:91`): each value is trimmed and
uppercased, unknown values return `ErrInvalidFollowedAction` (`invalid action`),
duplicates are dropped and the result is sorted. The web form mirrors the
allowed set in `FOLLOWED_ACTIONS` (`web/src/lib/constants.js:76`).

## Derived fields of `FollowedTable`

`Status`, `LastEventAt` and `EventsSinceFollowed` are computed by
`followedTableCoverageSelect` on every read, never stored
(`control-plane/internal/store/followed.go:192-240`):

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `status` | `string` | Coverage since `created_at` | `pending` (no matching event), `covered` (at least one) | `scanFollowedTableCoverage` (derived, not stored) |
| `last_event_at` | `time.Time` | Newest matching event `occurred_at` | Zero when `pending` | `scanFollowedTableCoverage` (derived, not stored) |
| `events_since_followed` | `int64` | Number of matching events | `>= 0` | `scanFollowedTableCoverage` (derived, not stored) |

A matching event must have the same `instance_id` and `database_name`, an
`occurred_at` at or after the followed row's `created_at`, and a folded
`schema.table` equal to the folded `object_name`:

```sql
LEFT JOIN audit_events ev ON ev.instance_id = ft.instance_id
    AND ev.database_name = ft.database_name
    AND ev.occurred_at >= ft.created_at
    AND sql_audit_unicode_lower(ev.object_name) = sql_audit_unicode_lower(ft.schema_name || '.' || ft.table_name)
```

(`followedTableCoverageSelect`). `sql_audit_unicode_lower` is a deterministic
SQLite scalar function registered by the store (`control-plane/internal/store/query.go:15-23`).
The join does not test `ev.action` against `followed_tables.actions`, so every
event on the table counts.

## `TableSummary` read model

`TableSummary` (`control-plane/internal/store/followed.go:293`) serves
`GET /api/followed-tables/summary`:

- It requires the four name parts; an empty range defaults to `24h`, and
  `ValidTableSummaryRange` accepts `1h`, `24h`, `7d`, `30d` and `all`
  (`followed.go:35-49`); anything else is `ErrInvalidTableSummaryRange`.
- It reuses `EventFilter{InstanceID, DatabaseName, Object: schema.table}`; for
  a fixed range `From = now - span` and `To = now + 1ns` (exclusive), while
  `all` has no time bounds (`TableSummary`, `eventConditions`).
- It returns the event total and latest `occurred_at`, per-action counts ordered
  by count descending then action, and the top 10 principals ordered by count
  descending then principal.

Unlike coverage, the summary does not need a `followed_tables` row: it works
for any table that has events with that exact case-insensitive `object_name`.

## Consistency rules

- **Replacement is atomic per instance and database.** `ReplaceInventory`
  begins a transaction, deletes `inventory_columns` then `inventory_tables` for
  the pair, inserts every table and column, and commits
  (`control-plane/internal/store/inventory.go:32-86`). Any error rolls the
  whole transaction back, so the previous snapshot stays; an empty snapshot
  clears the pair.
- **Only a complete stream replaces.** `ingest.Server.ReportInventory`
  accumulates batches and calls `ReplaceInventory` only after a batch with
  `complete = true`; an incomplete stream, a changed instance or database, a
  post-complete batch or a cap overflow is rejected first and leaves the
  snapshot untouched (`control-plane/internal/ingest/ingest.go:251-356`).
- **Reads are deterministic.** `InventoryTables` returns tables ordered by
  `schema_name, table_name` and columns ordered by `ordinal, column_name`,
  attaching each column to its table by schema and table name
  (`inventory.go:156-201`). `ListFollowedTables` orders by instance, database,
  schema and table; `ListFollowedTablesForDatabase` by schema and table
  (`followed.go:242-291`).
- **Counts are derived, not cached.** `InventoryCounts` counts tables and
  columns per pair (`inventory.go:142`), and `ListInventoryDatabases`
  aggregates them for the whole store (`inventory.go:98`).
- **Upsert preserves the coverage baseline.** `UpsertFollowedTable` inserts
  `created_at` once; the `ON CONFLICT` branch updates only `actions`, `label`
  and `updated_at` (`followed.go:114-166`), so editing a follow does not reset
  `events_since_followed`.
- **Timestamps are UTC text.** Every stored timestamp is formatted with
  `timeLayout` (`control-plane/internal/store/store.go:16`), which is fixed
  width and therefore sorts chronologically as text.

## Retention

- Inventory rows are not versioned: each accepted snapshot replaces the pair
  (`ReplaceInventory`); nothing keeps history.
- Followed rows stay until an operator deletes them (`DeleteFollowedTable`);
  neither migration declares a cascade.
- `audit_events` are pruned by the retention job
  (`control-plane/cmd/controld/retention.go:24`,
  `control-plane/internal/store/storage.go:DeleteEventsBefore`), which also
  removes the events coverage counts; see [states](states.md). Retention itself
  is owned by `docs/features/storage-and-retention/` (planned).
