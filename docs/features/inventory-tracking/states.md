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
  - control-plane/internal/ingest/ingest.go
  - agent/crates/agent-core/src/sqlserver_map.rs
  - control-plane/cmd/controld/retention.go
  - control-plane/internal/config/config.go
verified: 764583b
status: current
---

# States

## Followed table coverage

`status` is not a stored column. Every read recomputes it from `audit_events`
with `followedTableCoverageSelect`
(`control-plane/internal/store/followed.go:192-240`), so this is the observable
lifecycle, not a persisted state machine.

```mermaid
stateDiagram-v2
    [*] --> pending: POST /api/followed-tables
    pending --> covered: a matching event at or after created_at
    covered --> covered: more matching events
    pending --> pending: upsert (actions or label)
    covered --> covered: upsert (created_at preserved)
    covered --> pending: all matching events pruned
    pending --> [*]: DELETE
    covered --> [*]: DELETE
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| absent | pending | `POST /api/followed-tables` | table exists in inventory, valid actions, label <= 64 code points | `handleCreateFollowedTable`, `UpsertFollowedTable` |
| pending | covered | an audit event is stored | same `instance_id` and `database_name`, `occurred_at >= created_at`, folded `object_name` = folded `schema.table` | `followedTableCoverageSelect` |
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
- **Coverage ignores the followed actions.** The join matches instance,
  database, time and object name only (`followedTableCoverageSelect`), so an
  `INSERT` event marks a `SELECT`-only follow as covered.
- **Editing does not reset coverage.** `ON CONFLICT` leaves `created_at`
  untouched (`UpsertFollowedTable`), so changing actions or label keeps the
  original baseline.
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
