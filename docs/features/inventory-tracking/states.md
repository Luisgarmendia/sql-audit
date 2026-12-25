---
title: Inventory tracking — states
owner: TBD
sources:
  - control-plane/internal/store/followed.go
  - control-plane/internal/store/query.go
  - control-plane/internal/store/storage.go
  - control-plane/internal/store/inventory.go
  - control-plane/internal/store/migrations/0011_inventory.sql
  - control-plane/internal/store/migrations/0012_followed_tables.sql
  - control-plane/internal/store/migrations/0037_followed_object_type.sql
  - control-plane/internal/ingest/ingest.go
  - agent/crates/agent-core/src/sqlserver_map.rs
  - control-plane/cmd/controld/retention.go
  - control-plane/internal/config/config.go
verified: 764583b
status: current
---

# States

## Followed object coverage

`status` is not a stored column. Every read recomputes it from `audit_events`
with `followedTableCoverageSelect`
(`control-plane/internal/store/followed.go`), so this is the observable
lifecycle, not a persisted state machine. Tables and procedures share the same
lifecycle: `table_name` is the object name and coverage joins on
`schema_name || '.' || table_name`. Following is a platform bookmark over the
general server audit; nothing is written to SQL Server.

```mermaid
stateDiagram-v2
    [*] --> pending: POST /api/followed-tables
    pending --> covered: a matching event at or after created_at
    covered --> covered: more matching events
    pending --> pending: upsert (kind, label or legacy actions)
    covered --> covered: upsert (created_at preserved)
    covered --> pending: all matching events pruned
    pending --> [*]: DELETE
    covered --> [*]: DELETE
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| absent | pending | `POST /api/followed-tables` | valid `object_type` (`table` or `procedure`); for `table` the table exists in inventory; for `procedure` valid identifiers; label <= 64 code points; `actions` accepted but ignored | `handleCreateFollowedTable`, `UpsertFollowedTable` |
| pending | covered | an audit event is stored | same `instance_id` and `database_name`, `occurred_at >= created_at`, folded `object_name` = folded `schema.object` (for a procedure mainly `EXECUTE`) | `followedTableCoverageSelect` |
| covered | covered | a further matching event, or an upsert | same match; upsert keeps `created_at` | `followedTableCoverageSelect`, `UpsertFollowedTable` |
| covered | pending | retention deletes events | no matching event remains after the cutoff | `DeleteEventsBefore` plus the coverage join |
| pending / covered | absent | `DELETE /api/followed-tables` | the four-name key exists | `DeleteFollowedTable` |

## Inventory snapshot

There is no stored lifecycle to diagram. For one `(instance_id, database_name)`
pair the store either has no rows or exactly one complete snapshot:

- `ReportInventory` accumulates a whole database stream in memory and calls
  `ReplaceInventory` only after the final `complete` batch
  (`control-plane/internal/ingest/ingest.go:251-356`).
- `ReplaceInventory` deletes and re-inserts the pair in one transaction
  (`control-plane/internal/store/inventory.go:32-86`); an error or an
  incomplete stream leaves the previous snapshot, and a new complete snapshot
  replaces it. There is no partial, versioned or "stale" state in the store.

## Findings

- **`covered` is not terminal.** Retention deletes `audit_events` strictly
  before `now - retention_days` (`control-plane/cmd/controld/retention.go:runRetentionOnce`,
  `control-plane/internal/store/storage.go:DeleteEventsBefore`); the default is
  90 days and `0` keeps events forever
  (`control-plane/internal/config/config.go:127-135`). The coverage join counts
  only the surviving rows, so a followed table can return to `pending` after
  its events are pruned.
  > Inferred: a table followed longer than the retention window can show
  > `pending` even though it was audited, because its evidence was deleted.
- **Actions no longer drive anything.** `actions` is a compatibility column
  kept for rows created before v0.1.47; the API ignores it, the coverage join
  matches instance, database, time and object name only, and the summary counts
  every action. Following a table or procedure does not create, alter or drop
  any SQL Server audit specification.
- **Editing does not reset coverage.** `ON CONFLICT` leaves `created_at`
  untouched (`UpsertFollowedTable`), so editing a follow keeps the original
  baseline. It always updates `object_type` (the API defaults it to `table`
  when omitted) and `label` (an omitted label on `POST` stores the empty string
  `''`); `actions` keeps the stored legacy value when omitted, since the API
  ignores `actions` and sends none. A `procedure` `POST` requires the valid
  identifier fields `database_name`, `schema_name` and `table_name`
  (no inventory check); a `table` `POST` must exist in the stored inventory.
- **Categories and official limits.** DML and procedure `EXECUTE` only appear
  when the instance audits them (`dml` category, `SCHEMA_OBJECT_ACCESS_GROUP`);
  DDL when `ddl` is configured (`SCHEMA_OBJECT_CHANGE_GROUP`). The SQL Server
  2022 live probe (general audit `ddl`+`dml`, no database specifications)
  confirmed that `SELECT`/`INSERT`/`UPDATE`/`DELETE`, `ALTER`/`DROP TABLE`,
  `CREATE INDEX`, `ALTER INDEX` and `UPDATE STATISTICS` arrive with
  `object_name = schema.table`; index statements are recorded as DDL
  `ALTER_TABLE` on the table and the index name only appears in the statement.
  `TRUNCATE TABLE` is not listed as an audit action and produces no `TRUNCATE`
  event: the probe saw DDL `ALTER_TABLE` on the table (`success` true) plus DML
  `DELETE` on the table. `EXEC proc` arrives as DML `EXECUTE` on `schema.proc`;
  accesses performed inside a procedure or view are also recorded as `SELECT` on
  the underlying table. Statements that fail before execution (missing object or
  index) produce no event, and a runtime failure inside a procedure arrives with
  `success = true` because the flag reflects the permission check, not the
  statement outcome. `sp_rename` adds `EXECUTE sys.sp_rename` in `master` plus
  internal catalog noise where the table may appear only in the statement, so it
  may not match the followed object's `schema.table` name (see [Flows](flows.md)
  and [README](README.md)).
- **A procedure follow has no inventory guard.** For `object_type=procedure`
  the API never checks the inventory, so the row is created even if no
  snapshot lists the procedure; a table follow still requires the inventory
  row on every `POST`.
- **Only promoted object names match.** Coverage compares against
  `object_name`, which the agent fills as `schema.object` when available
  (`agent/crates/agent-core/src/sqlserver_map.rs`); an event without an object
  name never covers a table.
- **A follow can outlive its inventory row and become read-only.**
  `handleCreateFollowedTable` checks `InventoryTableExists` on every `POST`,
  so once the table leaves the inventory an edit answers 404
  `table not found in inventory`, while `GET /api/followed-tables` still lists
  the row and `DELETE` still removes it. `DatabasesView.svelte` builds its table
  list from the inventory and only indexes follows onto those tables, so the
  row is not visible there.
- **No cascade.** `followed_tables` is independent of the inventory rows
  (no `REFERENCES` in migrations 0011 or 0012), so deleting a follow leaves the
  inventory alone and replacing the inventory leaves the follow alone.
