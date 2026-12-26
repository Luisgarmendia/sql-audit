---
title: Audit log - data model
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
  - agent/crates/agent-core/src/sqlserver_map.rs
  - agent/crates/agent-core/src/sqlserver.rs
  - agent/crates/agent-core/src/exclusions.rs
  - proto/audit/v1/audit.proto
verified: 60577a0
status: current
---

# Data model

The audit log owns `audit_events`, the canonical stored event, and the read
models built over it: `Event`, `EventFilter`, `Instance` and `Database`
(`control-plane/internal/store/store.go:23`,
`control-plane/internal/store/query.go:58`, `query.go:272`, `query.go:342`). It
also owns `exclusion_rules`, the noise rules that decide which rows the agent
leaves out of the events it reads (they still remain in the SQL Server audit
files), because the log's noise view is the only place that creates and reads
them (`control-plane/internal/store/exclusions.go`,
`web/src/lib/NoiseView.svelte`).

```mermaid
erDiagram
    INSTANCES ||--o{ AUDIT_EVENTS : "instance_id (logical, no FK)"
    INSTANCES ||--o{ EXCLUSION_RULES : "instance_id (scope = instance)"
    AUDIT_EVENTS {
        TEXT id PK
        TEXT occurred_at
        TEXT received_at
        TEXT instance_id
        TEXT database_name
        TEXT engine
        TEXT category
        TEXT action
        TEXT principal
        TEXT client_host
        TEXT object_name
        INTEGER success
        TEXT severity
        TEXT session_id
        BIGINT sequence_no
        TEXT raw
        TEXT application_name
        TEXT statement
    }
    EXCLUSION_RULES {
        TEXT id PK
        TEXT scope
        TEXT instance_id FK
        TEXT field
        TEXT pattern
        INTEGER enabled
        TEXT note
        TEXT created_at
        TEXT updated_at
    }
```

`audit_events.instance_id` has no foreign key on purpose: ingest must not fail
or slow down on high-volume writes (`control-plane/internal/store/migrations/0001_init.sql:25`).
The relationship drawn to `instances` is logical, not enforced.
`exclusion_rules.instance_id` is a real foreign key
(`0004_exclusions.sql:8`), and SQLite enforces it because `Open` sets
`foreign_keys(1)` (`store.go:60`).

## `audit_events`

The canonical audit event, defined by `AuditEvent` in
`proto/audit/v1/audit.proto` (see [gRPC audit API § AuditEvent](../../api/grpc-audit.md#auditevent)).
Timestamps are TEXT in one fixed RFC 3339 UTC layout,
`2006-01-02T15:04:05.000000000Z`, so they sort chronologically
(`timeLayout`, `store.go:15`).

Writer legend for the table:

- `normalize` = `agent/crates/agent-core/src/sqlserver_map.rs:207`, which builds
  the event from a SQL Server audit row.
- `toStore` = `control-plane/internal/ingest/ingest.go:128`, which validates the
  gRPC event and maps it to `store.Event`.
- `InsertBatch` = `control-plane/internal/store/store.go:113`, which writes the
  row inside a transaction (`store.go:52` is the INSERT column list).

| Field | Type | Meaning | Valid values | Written by |
|---|---|---|---|---|
| `audit_events.id` | TEXT PRIMARY KEY | Event identity (`Event.ID`); the current agent derives `<instance_id>-<sequence_no>` so a replayed row keeps its id | Non-empty, unique | `normalize`, stored by `InsertBatch`; `toStore` rejects an empty id (`ingest.go:131`) |
| `audit_events.occurred_at` | TEXT NOT NULL | Source time of the event in UTC (`Event.OccurredAt`) | `timeLayout` text; required (`ingest.go:131`) | SQL Server `event_time` through `normalize` |
| `audit_events.received_at` | TEXT NOT NULL | Ingest time in UTC (`Event.ReceivedAt`) | `timeLayout` text | `toStore` sets it to the control-plane clock |
| `audit_events.instance_id` | TEXT NOT NULL | Audited instance (`Event.InstanceID`) | Non-empty; must match the agent certificate claim | `normalize` from the agent config; mismatches are rejected in `ReportEvents` (`control-plane/internal/ingest/ingest.go:216-220`) |
| `audit_events.database_name` | TEXT NULL | Database of the event; `NULL` means server level (`store.go:28`) | Any database name, or NULL | SQL Server audit row, cleaned by `normalize` (trimmed, empty becomes NULL: `clean`, `agent/crates/agent-core/src/sqlserver_map.rs:32`) |
| `audit_events.engine` | TEXT NOT NULL | Source engine (`Event.Engine`) | `sql_server`, `postgres`, `mysql`, `oracle` (`engineNames`, `ingest.go:112-117`); the current agent emits only `sql_server` | `toStore` from the proto `Engine` enum |
| `audit_events.category` | TEXT NOT NULL | Normalized category (`Event.Category`) | `login`, `ddl`, `dml`, `permission`, `admin` (`categoryNames`, `ingest.go:118-124`) | `toStore` from the proto `Category` enum, classified by `classify` |
| `audit_events.action` | TEXT NOT NULL | Normalized action, e.g. `LOGIN_FAILED`, `CREATE_TABLE` | Non-empty free text | `normalize` via `classify`; `toStore` rejects empty (`ingest.go:131`) |
| `audit_events.principal` | TEXT NOT NULL | Server principal that performed the action | Free text; may be empty when the engine reports none | `normalize` from `server_principal_name` |
| `audit_events.client_host` | TEXT NULL | Client IP/host | Free text or NULL | `normalize` from `client_ip` |
| `audit_events.object_name` | TEXT NULL | Canonical object name: `schema.object` when both exist, else the one present | Free text or NULL | `normalize` |
| `audit_events.success` | INTEGER NOT NULL | Outcome; Go `Event.Success` is a bool | `0` or `1` (`CHECK`, `0001_init.sql:38`) | `normalize` from `succeeded` |
| `audit_events.severity` | TEXT NOT NULL | Severity label | Free text; the current agent sends `info` | `normalize` |
| `audit_events.session_id` | TEXT NOT NULL | Engine session identifier | Free text; may be empty | `normalize` from `session_id` |
| `audit_events.sequence_no` | BIGINT NOT NULL | Per-instance ordering and dedup key (`Event.SequenceNo`, Go `uint64`) | `0`..`2^63-1`; unique per instance | `build_batch` assigns it (`agent/crates/agent-core/src/sqlserver.rs:888`); `InsertBatch` rejects values above `2^63-1` (`store.go:128`) |
| `audit_events.raw` | TEXT NOT NULL | Original engine payload as JSON | JSON object text | `normalize` |
| `audit_events.application_name` | TEXT NULL | Client application name; added by migration 0004 | Free text or NULL | `normalize` from `application_name` (`0004_exclusions.sql:21`) |
| `audit_events.statement` | TEXT NULL | Engine statement text, truncated by the agent to at most 4096 UTF-8 bytes plus a ` [truncated]` marker | Text or NULL (NULL for events stored before migration 0013 or with no statement) | `normalize` via `truncate_statement` (`0013_event_statement.sql:4`, `audit.proto` comment on `AuditEvent.statement`) |

`Event` mirrors these columns; nullable columns are `*string`
(`DatabaseName`, `ClientHost`, `ObjectName`, `ApplicationName`, `Statement`)
and the two timestamps are parsed back from `timeLayout`
(`store.go:23-45`, `scanEvent` in `query.go:82`). The JSON shape is
`eventResponse` (`control-plane/internal/api/handler.go:303`) and is listed in
[HTTP API § Events](../../api/http.md#events).

### Keys and indexes

| Index | Definition | Serves | Migration |
|---|---|---|---|
| `idx_audit_events_instance_id` | `(instance_id)` | Instance scoping | `0001_init.sql:45` |
| `idx_audit_events_category_action` | `(category, action)` | Category and action filters | `0001_init.sql:46` |
| `idx_audit_events_instance_sequence` | UNIQUE `(instance_id, sequence_no)` | Dedup key within an instance | `0001_init.sql:48` |
| `idx_audit_events_occurred` | `(occurred_at DESC, sequence_no DESC)` | Default ordering and pagination | `0005_perf.sql:4` |
| `idx_audit_events_instance_occurred` | `(instance_id, occurred_at DESC, sequence_no DESC)` | Instance-scoped pages | `0005_perf.sql:5` |
| `idx_audit_events_failed` | `(occurred_at) WHERE success = 0` | Failed-event pages | `0005_perf.sql:6` |
| `idx_audit_events_category_occurred` | `(category, occurred_at)` | Category plus time range | `0005_perf.sql:7` |
| `idx_audit_events_occurred_seq_id` | `(occurred_at DESC, sequence_no DESC, id DESC)` | Bounded grouped list window order | `0049_grouped_perf.sql:4` |
| `idx_audit_events_instance_occurred_session` | `(instance_id, session_id, occurred_at)` | Split-statement candidate lookup | `0049_grouped_perf.sql:11` |

### Write invariants

- `InsertBatch` uses `ON CONFLICT DO NOTHING`: duplicates by `id` or by
  `(instance_id, sequence_no)` are counted and skipped, not raised, and an
  out-of-range `sequence_no` is counted as rejected (`store.go:113-153`).
  `Insert` (single event) instead returns `ErrDuplicateEvent` on a unique
  violation (`store.go:91-106`).
- Ingest counts duplicates as accepted in `ReportSummary` so the agent can
  advance its cursor; only invalid events count as rejected
  (`control-plane/internal/ingest/ingest.go:144-150`).

### Retention

- `retention_days` defaults to 90 (`DefaultRetentionDays`,
  `control-plane/internal/store/storage.go:15`) and `0` keeps events forever
  (`storage.go:90`).
- `DeleteEventsBefore` removes rows with `occurred_at` strictly before the
  cutoff in batches of at most 5000 (`RetentionDeleteBatch`, `storage.go:17`),
  each batch in its own transaction (`storage.go:135-170`). The scheduled loop
  is `runRetentionLoop`/`runRetentionOnce` (`control-plane/cmd/controld/retention.go`),
  every `retention_interval` (default 1h, `control-plane/internal/config/config.go:58-59`).
- A deleted event takes its `raw` and `statement` with it. Backup copies are
  outside this feature; see `docs/features/storage-and-retention/` (planned).

## Read models

### `EventFilter`

`EventFilter` is the input of `QueryEvents` and `Overview`
(`query.go:58-72`). Empty strings and zero times apply no filter. The HTTP
parameter names that fill it are owned by
[HTTP API § Events](../../api/http.md#events).

| Field | Type | SQL effect | Notes |
|---|---|---|---|
| `InstanceID` | string | `instance_id = ?` | |
| `DatabaseName` | string | `database_name = ?` | |
| `Category` | string | `category = ?` | |
| `Action` | string | `action = ?` | |
| `Object` | string | `sql_audit_unicode_lower(object_name) = sql_audit_unicode_lower(?)` | Exact, case-insensitive |
| `Statement` | string | Same fold over `statement` | Exact, case-insensitive |
| `Label` | string | Trimmed; `EXISTS` in `followed_tables` on `label` OR in `inventory_columns` on `sensitivity_label`, matching `schema_name.table_name` to `object_name` in the same instance and database | Empty disables it (`query.go:137-151`) |
| `From` | time.Time | `occurred_at >= ?` | Inclusive, formatted UTC with `timeLayout` |
| `To` | time.Time | `occurred_at < ?` | Exclusive (`query.go:167-174`) |
| `Success` | *bool | `success = ?` (`0`/`1`) | nil applies no filter |
| `Query` | string | `%pattern%` over `principal`, `action`, `client_host`, `object_name`, `database_name`, `application_name` | Pattern lowercased and `%`, `_`, `\` escaped by `escapeLike`, matched against `LOWER(column)` (`query.go:102`, `query.go:161-165`) |
| `Limit` | int | `LIMIT ?` | `<= 0` uses 50 (`DefaultEventLimit`); above 500 is clamped to `MaxEventLimit` (`query.go:187-193`) |
| `Offset` | int | `OFFSET ?` | Must be `>= 0`; a negative value is an error (`query.go:184-186`) |
| `IncludeBatches` | bool | omits the hidden `BATCH_COMPLETED`/`RPC_COMPLETED` actions when false | `include_batches=1` opts into showing batch rows (`query.go:202-204`) |
| `Grouped` | bool | selects `QueryEventGroups` instead of `QueryEvents` | `grouped=1` pages logical groups; false keeps the flat list |

`eventConditions` builds the shared WHERE clause (`query.go:115`). With
`scopeOnly` (used by `Overview`) only instance, database and time range are
applied, so the overview total always matches the scoped event list
(`query.go:235-269`).

> Inferred: the substring search lowercases the pattern with Go
> `strings.ToLower` but compares against SQLite `LOWER`, which folds ASCII only
> (`query.go:15-17` explains why exact matches use
> `sql_audit_unicode_lower` instead); non-ASCII search terms can therefore miss
> rows the exact filters would find.

### Query grouping read models

`QueryEventGroups` (selected by `Grouped`) reuses `EventFilter` and read-time
projections, without new tables or columns; migration 0049 adds the two
indexes below. `EventGroupPage` (returned by `QueryEventGroupsPage`) carries
the page `Groups`, `Total`, `ScanCapped`, and `QueryResults`; `QueryEventGroups`
wraps it. `EventGroup` is one logical list row: `ID`, `Role` (`parent` or
`standalone`; a child appears only inside its parent's `Children`), optional
`ParentID`, `Link` (`linked`, `ambiguous` or `missing`), the base `Event`,
`Statement` (joined/full for a split run or batch parent), `SplitPart`,
`StatementIncomplete`, `MissingParts`, `MissingEnd`, `Children`, and
`ChildrenTotal`. `EventGroupChild` is one child summary: the access `Event`,
`Statement` (joined when that child was itself a split run), `SplitPart`,
`StatementIncomplete`, `MissingParts`, `MissingEnd`, `Link` (`linked`) and
derived query annotations; the JSON child omits `raw`.

| Bound or rule | Value | Source |
|---|---|---|
| Children returned per group | at most 100 (`MaxGroupChildren`); `ChildrenTotal` keeps the real count and `children_truncated` flags the cut | `store/event_groups.go` |
| Split statement reconstruction | at most 64 parts and 256 KiB joined SQL (`MaxStatementParts`, `MaxJoinedStatementBytes`); missing ranges or a full last record set `StatementIncomplete` | `store/event_parts.go` |
| Child order | chronological ascending by audit file position when available, then `occurred_at`, `sequence_no`, `id` | `store/event_groups.go:sortLogicalUnitsAsc` |
| Group order and paging | latest matched occurrence descending (`occurred_at` desc, `sequence_no` desc, `id` asc ties); `limit`/`offset` page groups, never splitting a group; `total` is exact unless the scan is capped, then `offset + len(page)` | `store/event_groups.go:QueryEventGroupsPage` |
| Bounded scan window | newest matching events, `scan_cap = min(max(5000, (offset+limit)*4), 20000)`, read with `LIMIT scan_cap+1` to detect truncation; only this window is grouped/counted | `store/event_groups.go:groupScanCap`, `recentEventsForWhere` |
| Batch context bound | per `(instance_id, database_name)`: batches ending in `[oldestWindowEvent, newestWindowEvent]` newest first plus batches ending up to 24 h after the newest event nearest first; each phase loads `max(2000, 2 * window events)` capped at 20000 (up to 2x per pair); detail child lookup caps candidate access rows at 5000 per instance/database window and reloads batches with the same bounds | `store/link.go:loadBatchEventsFor`, `batchLoadLimitFor`, `linkedAccessEventsForTargets` |
| Split-statement rule | shared `statementRuns`: `sequence_group_id` + increasing `sequence_number`, else the conservative legacy fallback; time+session alone never joins; part lookup is skipped when no window event has `sequence_group_id` or a full statement record | `store/statement_parts.go`, `store/event_parts.go` |
| Batch link | same `connection_id` + `database_name`, duration window, smallest `batch_end`, statement containment tie-break; `ambiguous`/`missing` stay standalone; `session_id` never links | `store/link.go` |

The detail `EventGroupForEvent` returns the same `EventGroup` context for one
event (batch `parent`, linked `child`, or `standalone`) and lists all linked
children of the batch (bounded to 100 returned, total kept), independent of
list filters. `EventParts` returns the ordered parts, joined SQL, missing
ranges and UTF-8 byte `Offset`/`Length` spans into `JoinedStatement`.

### `Instance` and `Database`

Both are read-only projections over `instances`, `agents` and `audit_events`.

| Type | Fields | Query | Consumers |
|---|---|---|---|
| `Instance` (`query.go:272`) | `ID`, `Name`, `Engine`, `Host`, `Port`, `Environment`, `Categories`, `EventCount`, `LastEventAt`, `AgentStatus`, `AgentLastSeenAt`, `RevokedAt` | `ListInstances` (`query.go:289`): every instance, `LEFT JOIN` an aggregate of its events and its most recently seen agent | `GET /api/instances` (`handler.go:515`), web instance options and `InstancesTable.svelte` |
| `Database` (`query.go:342`) | `InstanceID`, `DatabaseName`, `EventCount`, `LastEventAt` | `ListDatabases` (`query.go:352`): `database_name IS NOT NULL`, optional instance, `GROUP BY instance_id, database_name`, ordered by both | `GET /api/databases` (`handler.go:552`), overview agent scoping (`handler.go:666`), web database options and `DatabasesView.svelte` |

## `exclusion_rules`

Noise rules, created from the console or the API and pushed to agents. Pattern
semantics are documented in the migration comment
(`0004_exclusions.sql:1-4`) and enforced by the application
(`control-plane/internal/store/exclusions.go:103`).

| Field | Type | Meaning | Valid values | Written by |
|---|---|---|---|---|
| `exclusion_rules.id` | TEXT PRIMARY KEY | Rule identity | 32 hex characters from 16 random bytes (`newID`, `control-plane/internal/store/alarms.go:103`) | `CreateExclusion` (`exclusions.go:207`) |
| `exclusion_rules.scope` | TEXT NOT NULL | Whether the rule applies everywhere or to one instance | `global` or `instance` (`CHECK`, `0004_exclusions.sql:7`); `ExclusionScopeGlobal`/`ExclusionScopeInstance` (`exclusions.go:16-17`) | `CreateExclusion`; immutable (`UpdateExclusion`, `exclusions.go:307`) |
| `exclusion_rules.instance_id` | TEXT NULL REFERENCES `instances(id)` | Target instance for `scope = instance` | NULL for global, a known instance id otherwise (`CHECK`, `0004_exclusions.sql:15`); unknown id is `ErrExclusionInstanceNotFound` | `CreateExclusion`; immutable |
| `exclusion_rules.field` | TEXT NOT NULL | Event attribute the pattern tests | One of `principal`, `database`, `action`, `object`, `client_host`, `application` (`ExclusionFields`, `exclusions.go:36`) | `CreateExclusion`; immutable |
| `exclusion_rules.pattern` | TEXT NOT NULL | Case-insensitive glob | Non-empty, at most 256 characters, no control characters (`ValidateExclusionPattern`, `exclusions.go:103`); `*` any run, `?` one character | `CreateExclusion`, `UpdateExclusion` (`exclusions.go:307`) |
| `exclusion_rules.enabled` | INTEGER NOT NULL DEFAULT 1 | Whether the rule is pushed and previewed | `0` or `1` (`CHECK`) | `CreateExclusion` (default true in the API, `control-plane/internal/api/exclusions.go:129`), `UpdateExclusion` |
| `exclusion_rules.note` | TEXT NOT NULL DEFAULT '' | Free-form operator note | Any text | `CreateExclusion`, `UpdateExclusion` |
| `exclusion_rules.created_at` | TEXT NOT NULL | Creation time | `timeLayout` text | `CreateExclusion` |
| `exclusion_rules.updated_at` | TEXT NOT NULL | Last change time | `timeLayout` text | `CreateExclusion`, `UpdateExclusion` |

`DeleteExclusion` removes a rule (`exclusions.go:334`); `ListExclusions`
returns all rules or the global ones plus those of one instance
(`exclusions.go:280`); `EffectiveExclusions` returns only enabled global plus
enabled instance rules, ordered by creation time then insertion order
(`exclusions.go:289`).

### Pattern semantics

- Control plane: `GlobMatch` and `GlobToLike`
  (`exclusions.go:132`, `exclusions.go:159`) implement `*` and `?`, fold ASCII
  letters only (`foldRunes`), and never treat the pattern as a regex.
- Agent: `agent/crates/agent-core/src/exclusions.rs` also accepts `[*]`, `[?]`
  and `[[]` as literal characters, caps patterns at 512 characters, applies at
  most 500 rules (`MAX_RULES`) and always excludes its own connection
  application `SQL Audit Agent` (`SELF_APPLICATION`).
- The database `CHECK` constraints guard scope, the scope/`instance_id`
  pairing, field and `enabled`; length, control characters and glob validity
  are application checks.

### Effect on the log

An exclusion rule never deletes or hides a stored event: the read queries in
`query.go` do not join `exclusion_rules`. It works at the source instead:

1. `FetchConfig` returns the effective rules to the agent
   (`control-plane/internal/ingest/ingest.go:372`).
2. The agent turns them into SQL predicates (`build_predicates`,
   `exclusions.rs:233`) so matching rows are never read from SQL Server
   (`exclusions.rs:1`). SQL Server still writes them to the `.sqlaudit` files;
   exclusions never change the audit `WHERE` predicate.
3. `PreviewExclusion` (`exclusions.go:408`) and `SuggestExclusions`
   (`exclusions.go:440`) estimate a rule's effect over already-stored events,
   counting in SQL with `LIKE ... ESCAPE` and never loading event rows.

## `q` search modes

`q` uses the FTS5 index (`audit_events_fts`, see
[Storage and retention](../storage-and-retention/README.md#full-text-search-index)) when the index
is `ready` and `q` contains only letters, digits and spaces: whole words, case-insensitive prefix
match, ANDed, over the same six columns. Otherwise (index building or unavailable, or `q` has
punctuation such as `.`, `%`, `_`, `\`) it falls back to the substring `LIKE` search described
above. Difference: the index matches tokens (`ali` matches `alice`, `lic` does not), `LIKE` matches
any substring.

`statement_q` (additive) does the same for the statement text: words of the statement, prefix
match, ANDed, via FTS5 when ready, otherwise a substring `LIKE`. The `statement` parameter keeps its
exact, case-insensitive match.
