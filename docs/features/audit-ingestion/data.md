---
title: Audit ingestion — data model
owner: TBD
sources:
  - proto/audit/v1/audit.proto
  - agent/crates/agent-core/src/sqlserver_map.rs
  - agent/crates/agent-core/src/sqlserver_inventory.rs
  - agent/crates/agent-core/src/sqlserver_baseline.rs
  - agent/crates/agent-core/src/sqlserver_cursor.rs
  - agent/crates/agent-core/src/buffer.rs
  - agent/crates/agent-core/src/exclusions.rs
  - control-plane/internal/ingest/**
  - control-plane/internal/store/store.go
  - control-plane/internal/store/inventory.go
  - control-plane/internal/store/agents.go
  - control-plane/internal/store/certificates.go
  - control-plane/internal/store/migrations/**
verified: 9f718a2
status: current
---

# Data model

Audit ingestion carries the wire entities `AuditEvent`, `InventoryBatch` (with
`InventoryTable` and `InventoryColumn`), `BaselineBatch` (with `BaselineItem`),
`AuditConfig` and `ExclusionRule`, plus two on-disk records. The wire contract is `proto/audit/v1/audit.proto`;
its full message reference (field numbers, optional presence, enum numbers) is
[the gRPC audit API](../../api/grpc-audit.md). This document records the fields
as the agent produces them and the rules that fill them.

```mermaid
erDiagram
    AUDIT_CONFIG ||--o{ EXCLUSION_RULE : contains
    INVENTORY_BATCH ||--o{ INVENTORY_TABLE : carries
    INVENTORY_TABLE ||--o{ INVENTORY_COLUMN : has
    AUDIT_EVENT {
        string id PK
        timestamp occurred_at
        timestamp received_at
        string instance_id
        string database_name
        string engine
        string category
        string action
        string principal
        bool success
        uint64 sequence_no
        string raw
        string statement
    }
    AUDIT_CONFIG {
        string instance_id
        int32 config_refresh_seconds
    }
    EXCLUSION_RULE {
        string id
        string field
        string pattern
    }
    INVENTORY_BATCH {
        string instance_id
        string database_name
        bool complete
    }
    INVENTORY_TABLE {
        string schema_name
        string table_name
    }
    INVENTORY_COLUMN {
        string name
        int32 ordinal
        string data_type
        bool nullable
        bool is_computed
        string sensitivity_label
        string sensitivity_information_type
        string sensitivity_rank
    }
```

## `AuditEvent`

One canonical, engine-independent event (`audit.proto:AuditEvent`). The SQL
Server source fills it in `agent/crates/agent-core/src/sqlserver_map.rs:normalize`;
the control plane re-stamps `received_at` in
`control-plane/internal/ingest/ingest.go:toStore`.

| Field | Type | Meaning | Values / units | Written by |
|---|---|---|---|---|
| `id` | `string` | Event identity and primary key | `<instance_id>-<sequence_no>` | `normalize` |
| `occurred_at` | `Timestamp` | Source time, UTC | From SQL Server `event_time` (`datetime2(7)`, 100 ns source precision); `Timestamp` seconds + nanos | `normalize` |
| `received_at` | `Timestamp` | Ingest time, UTC | Control-plane clock; the agent leaves it unset | `ingest.toStore` (server) |
| `instance_id` | `string` | Instance that produced the event | Must equal the client-certificate identity; checked per event | Agent config (`INSTANCE_ID`) |
| `database_name` | `optional string` | Database of the audited action | Absent means server level; blank is turned into absent | `normalize` (`clean`) |
| `engine` | `Engine` | Source engine | `ENGINE_SQL_SERVER` from this agent | `normalize` |
| `category` | `Category` | Normalized category | See the mapping below | `sqlserver_map.classify` |
| `action` | `string` | Normalized action name | See the mapping below | `sqlserver_map.classify` |
| `principal` | `string` | Login principal | `""` when SQL Server reports none | `normalize` |
| `client_host` | `optional string` | Client host (`client_ip`) | Absent when blank | `normalize` |
| `object_name` | `optional string` | Object acted on | `schema.object`, or the only part present | `normalize` |
| `success` | `bool` | Whether the action succeeded | `succeeded` | `normalize` |
| `severity` | `string` | Severity label | Always `info` from the agent | `normalize` |
| `session_id` | `string` | SQL Server session id | Decimal text, `""` when absent | `normalize` |
| `sequence_no` | `uint64` | Ordering and dedup key within an instance | Starts at the cursor's sequence; incremented only for emitted events | `sqlserver_paging.rs:settle` |
| `raw` | `string` | Original row as JSON | Object with `event_time` (`%Y-%m-%dT%H:%M:%S%.9f`), `action_id`, `class_type`, `succeeded`, `session_id`, `server_principal_name`, `database_name`, `schema_name`, `object_name`, `client_ip`, `statement` (untruncated), `additional_information`, `file_name`, `audit_file_offset`, `sequence_number`; when the server reports them, `sequence_group_id` (lowercase hex), `connection_id`, `affected_rows`, `response_rows` and `duration_milliseconds` | `normalize` |
| `application_name` | `optional string` | Client application | Absent when blank | `normalize` |
| `statement` | `optional string` | Statement text | At most 12,000 UTF-8 bytes (a full record of 4,000 UTF-16 units), cut on a character boundary, never trimmed; ` [truncated]` appended only when cut; absent when the engine gave none | `normalize` (`truncate_statement`) |

Storage adds the same event to `audit_events` (`store.Event`,
`control-plane/internal/store/store.go`). Deduplication uses the primary key
### Reading without losing rows

`fn_get_audit_file(pattern, file, offset)` returns only what follows the block at
`offset`, and many records share one offset. Passing the offset of the last row read
skipped the rest of its block (lost rows at every full page, up to 0.1.43).

- The cursor keeps a **resume block**: one that is followed by another block in what was
  read, so all its rows were delivered. The next read starts after it. The last block is
  read again on every poll and its delivered rows are recognised by a fingerprint of
  their content (`done` in the cursor file), so rows added to it later are not lost. A
  poll that finds the newest blocks holding the same number of records as when nothing
  was new reads no row: it costs only the block query.
- Rows are read in position order (file creation time from the file name, file name,
  offset), not by `event_time`: a record written late with an older time is still read.
  Events can therefore arrive slightly out of time order.
- A block larger than a page progresses: a page asks for the delivered rows plus 1,000.

### Files of the folder

Each file is read on its own, with its own resume block, so two audits in one folder,
a clock that steps back or a name out of order hide nothing. Every poll lists the folder
(`sys.dm_os_enumerate_filesystem`) and asks which file each audit is writing
(`sys.dm_server_audit_status`):

Nothing SQL Server says about the folder can be taken at its word: an answer may be
missing, late or partial. So no answer makes the agent forget a position, and no file is
closed for good.

A removed file is reported only if it was not confirmed read to its end: a read found
nothing new while no audit was said to write it, and a later listing still showed it, with
the same size and write time and unnamed. An empty answer alone proves nothing, since SQL
Server answers no rows and no error for a deleted file. A file that never gave a record is
not confirmed unless its size is zero. A file removed between the last read of it as the written file and the next poll is
reported even when nothing was lost.

A file — whether an audit names it as open or not — whose last read found nothing new is
asked about at growing intervals, 5 s doubling up to 4 minutes, while the folder listing
still reports the same facts. New or changed listing facts, a names-only listing, a file
becoming named, a missing file that an audit names, and an agent restart force an
immediate check. New data is detected on the next poll when the listing facts change, or
within at most 4 minutes if SQL Server keeps listing a file stale while it grows (write
time has one second resolution, so a record can wait those 4 minutes). A file whose query
times out waits from 1 minute up to an hour and holds back no other. In a simulated
10-minute, 16-named-file post-restart scenario this cut per-file newest queries from 1920
to 112 (about 17x); query counts are the proxy, with no real CPU measurement.

**Upgrading:** if the first listing is short, a file it misses that is older than the old
position is read from its start later, and its records are stored twice. Taking older
names as read would instead lose files created after the clock was set back.

Size and times only ever wake a file: a position is never discarded for them. With
`RESERVE_DISK_SPACE = ON` a file is preallocated, does not grow while written and is
truncated when closed, and on Linux its creation time says nothing. A file name carries
the audit's GUID and the time the file was created, so a name is not used twice; a file
someone overwrites under the same name is read on from the kept position, not from its
start.

| File | What happens |
| --- | --- |
| Written by an audit of this instance | Read, and kept open; quiet polls back off up to 4 minutes while the listing facts stay the same. |
| New, written by none | Read from its start if the `server_instance_name` of its first record is a name this instance has had; otherwise ignored, logged once with that name. |
| With no record yet | Looked at again when it changes, when an audit is said to write it, and hourly. Never finished. |
| Known, written by none | Finished when its end is found twice, ten minutes apart, with nothing changed. None is finished while SQL Server names no written file. |
| Finished | Keeps its position. Read again from there when an audit is said to write it, when its size or times in the listing differ, and hourly. |
| Ignored | Read if an audit is said to write it; asked again when it changes, and hourly. |
| Missing from the listing | After a minute, if not confirmed read to its end, a warning in the log and in the path's health; its position is kept for a day. |

A listing that fails or comes back empty, once files have positions of their own, is an
error of the path, retried: the known unfinished files are still read and nothing is
forgotten. New files are not seen until the listing answers again, also when the
permission was revoked for good. One poll starts no further file after a minute.

**Requirements:** SQL Server 2017 or later (Windows and Linux) and `VIEW SERVER STATE`,
which the `agent-permissions` script grants. `dm_os_enumerate_filesystem` is not
documented by Microsoft. A path that never had positions by file, on SQL Server 2016,
Azure SQL, without the permission or with an empty listing, is read with one position
(and then **each audit needs its own folder**, and only the agent log says so).

At most 64 files that no audit writes are identified, and 64 read, per poll.

A batch file that cannot be read is kept as `<cursor file>.pending.damaged-<time>` and
reported in the path's health. A position or batch that cannot be written stops its path,
which retries; the others go on. On Windows a second agent cannot start on the same state
folder (`<cursor file>.lock`). On Linux the agent takes an abstract Unix socket instance
lock per canonical data directory before opening the buffer, so a second pipeline
(foreground or service) fails fast for the same data directory; management commands are
not blocked.

**Cursor files of older versions** are read: files whose name is older than the file of
their position count as already read (one still being written is read for what is newer
than that position), and the rest are read from the position on. Nothing already sent is
sent again, with one exception below. Rows an older agent skipped stay skipped unless a
safe recovery pass (`.recover`, below) re-reads the surviving files.

**Upgrading from 0.1.43 with two audits in one folder while it is behind** sends rows
twice. 0.1.43 had read the older, still written file up to the moment it moved on to the
newer one, and saved nothing that says when that was. The new agent reads that file for
everything newer than the last row delivered, so these are sent again: its rows newer
than that row and written before 0.1.43 moved on (as many as the backlog; a few or none
when the agent was up to date). Its rows older than that row that 0.1.43 never read stay
unread unless a safe recovery pass re-reads the file. **Upgrade when the agent is up to
date** (`sql poll idle` in its log).

**Roll back only when the agent is caught up** (`sql poll idle` in its log). Rolling back to 0.1.43 or 0.1.42 sends nothing again: the cursor file also keeps the
newest record delivered, and the older agent starts after it. Records older than that in
a file not yet read to its end are not read by the older agent.

**Reading again (`<cursor file>.reread`)** is an explicit destructive choice, never
automatic: create an empty file named `<cursor file>.reread` (one per cursor file, beside
the buffer) and restart the agent. It reads every audit file that still exists and clears
an in-progress recovery flag, so its events are normal (`recovered=false`). Event identity
is `<instance>-<sequence_no>`, assigned by the agent, so **every row is stored again as a
new event**: duplicates, alarms raised again for old events, and events that retention had
deleted come back. The cost is the whole backlog at 1,000 rows per query, each query
scanning what is left of the files.

**Safe recovery (`<cursor file>.recover`)** re-reads the surviving files without
duplicating stored events or re-evaluating alarms. Create an empty file named
`<cursor file>.recover` beside each cursor file and restart the agent. A multi-path agent
has one cursor per path, so create one marker beside each path's cursor; an older agent
that does not know the marker ignores it. At startup the agent removes the marker, discards
any pending staged batch, keeps its sequence counter and server names, resets the read
position like `.reread`, and persists `recovering=true` in the cursor. While recovering,
every event emitted by the SQL Server source carries `recovered=true`; idle, quiet and
slow backoff are bypassed for open and closing files so every listed file is scanned, and
new or rotated files read during the pass are also marked recovered. The pass ends on a
poll with `recovering=true`, no events, no read error and no work cut off; the agent then
persists `recovering=false` and logs once. The flag survives crashes and restarts mid-pass,
so the pass resumes; after it clears, new rows are normal events (`recovered=false`).

Rows read during recovery get new sequence numbers like `.reread`, but the control plane
deduplicates them by source key. Migration `0046_event_recovery.sql` adds
`audit_events.recovered` (default 0) and `audit_events.source_key`; normal inserts write
`recovered=0` and the source key (position key from `raw.file_name`, `audit_file_offset`
and `sequence_number` when valid, else content key over stable stored columns). Recovered
events are deduplicated by the per-instance multiset of `source_key` against existing rows
(all rows, including previously recovered ones; batch key lookups use chunks of 400): only
occurrences beyond the stored count are inserted, with `recovered=1`. Legitimate repeated
identical rows are preserved by the counts, and a second recovery pass inserts nothing.
Rows from earlier `.reread` runs are not cleaned.

Recovered rows remain visible in the event list (Registro), reports, coverage, evidence,
export, archive and full-text search like any other event. Alarm rule evaluation,
`after_failures` counting and first-seen learning exclude `recovered=1` rows, so recovered
events do not raise alarms or open incidents, do not count as failures or as the success
after failures, and do not teach or trigger first-seen rules. Recovery cannot bring back
records in audit files deleted or rolled off before the pass scans them; the server cannot
know missing interior rows, so only surviving files can be recovered.

### Coverage, delivered progress and degraded exclusions

The heartbeat's `AuditHealth` reports coverage and delivery facts per audit path (fields
in [the gRPC audit API](../../api/grpc-audit.md)):

- **Coverage** reuses the per-poll folder listing: `audit_files` is the number of listed
  files, `total_file_bytes` the sum of their sizes and `oldest_file_unix_ms` the oldest
  usable file time (UTC ms; 0 when unknown). No extra file IO is done. On Linux the
  listing creation time may be a 1601 placeholder, so the agent uses a conservative
  estimate from the oldest file's `last_write_time` (coverage appears slightly shorter,
  warning early); if neither time is usable it reports 0 and no coverage reason is
  produced. `max_file_size_bytes` and `max_rollover_files` come from
  `sys.server_file_audits` in the health catalog query; a missing/non-file audit or NULL
  leaves them 0.
- **File progress** tallies delivered events per audit file from `raw.file_name` in memory
  since the agent process started (`SharedPollHealth::record_delivered` at cursor commit).
  The heartbeat carries at most 200 files per path, busiest first then newest, only files
  with rows delivered > 0; the map is bounded (evicts the least busy/oldest entry), so
  memory never grows with rollover. Counts reset on restart and cover only reported files.
  The platform compares them with stored events per file for reconciliation; a network
  backlog or rejected events show as differences.
- **Degraded exclusions**: when SQL Server rejects the exclusion rules (error 191, 701,
  8003, 8621, 8623, 8631, 8632 or a timeout), `RuleFit` reduces the rules as before, but
  retries the FULL set 10 minutes after degrading, then doubling the wait up to 60 minutes.
  A rule change or startup retries the full set immediately; a successful full retry
  clears the degraded state and resets the wait to 10 minutes. The text states how many
  rules apply, the cause and when the full set will be retried; it goes to
  `AuditHealth.degraded_message`, never to `last_error_code`/`last_error_message`. The
  platform maps it to warning `exclusions_degraded` (old agents that put it in
  `last_error_message` still show critical `read_error`). The control plane stores the
  heartbeat's new fields in `agent_audit_health` (migration 0040, `degraded_message`
  never copied to `last_error_*`) and replaces the instance's `agent_file_counts` from
  `file_progress` (at most 200 distinct files; empty names and zero rows skipped; an
  empty report clears them). Health computes coverage from the newest active path
  (`coverage_at_risk` at 50% of the window, `coverage_exceeded` at the full window,
  also while offline), and reconciliation compares `agent_file_counts` with stored
  events per file since the stored agent start; seals chain closed UTC hours over
  stored events. See [Agent audit health](../agents/README.md).

### Text is read as bytes; unreadable records

SQL Server cuts values at UTF-16 units, so a column can end in half a surrogate pair.
The agent reads every text column as `varbinary` and decodes it, putting U+FFFD where
the text is not valid UTF-16. For `statement`, `raw` keeps the cut half as
`statement_head_surrogate` / `statement_tail_surrogate` (four hex digits) so the control
plane can join the two parts into the original character. A lone half that was in the
original statement stays U+FFFD: the event text cannot carry it.

A record never blocks the ones after it:

- A value that cannot be converted leaves its column out. The event is sent with
  `raw.unreadable` listing the columns, a statement of `[unreadable audit record: ...]`
  when none could be read, and action `UNREADABLE_RECORD` when the action is unknown.
  Category exclusions of the agent do not drop it.
- A read that cannot be decoded is retried on a new connection, like any lost one. Only
  after it fails three times, always on the same row, while other rows read, is that row
  read one column at a time: every column that can be read is kept and only the others
  are listed (`["record"]` when none can). A column that cannot be read is `null` in
  `raw`: nothing is invented. When `succeeded` or the action is unknown the action is
  `UNREADABLE_RECORD` (the event's `success` is then `true` if the result is unknown,
  because the contract has no third value and it must not count as denied).
- A column that cannot be converted on every row of a page stops the reading and is
  reported as the path's error: nothing is passed over.
- Connection, TLS and SQL Server errors (permissions included) are retried as before.

The agent logs each unreadable record. For ten minutes after the last one, the path
reports the count since the agent started as an informational notice (`AuditHealth.notice`),
not as a read error; then it clears, so that a later problem changes the status again.
The control plane maps a non-empty `notice` to warn `audit_notice`, separate from
`read_error`; real read errors stay in `last_error_code`/`last_error_message`, and older
agents that still put notices in `last_error_message` show `read_error`.

### Split records and connections

SQL Server writes one long audit record as several rows that share
`sequence_group_id` and count up in `sequence_number`. Rows are parts of one statement
only when they share that id; time, session and action are not enough.
`connection_id` identifies the connection that ran the statement.

**Observed on SQL Server 2022 (CU28, Linux):** `connection_id` is present and
non-null in `sys.fn_get_audit_file`, unique per connection and stable across that
connection's batches. `session_id` is reused across connections, so it cannot link
them. The agent on this branch stores `connection_id` in `raw` (and
`sequence_group_id` as lowercase hex), so the control plane uses it at read time.

At read time `statementRuns` decides the parts of one statement and is the single
rule for `split_part`, `distinct_statements` and grouped rows: with
`sequence_group_id` the same id ordered by increasing `sequence_number`; without
it only the conservative legacy fallback (consecutive `sequence_no`, same action,
object, principal and database, every prior part filling a 4000-unit record).
The grouped list collapses a run into one logical item with the joined SQL, and
the detail reconstructs at most 64 parts / 256 KiB with UTF-8 byte `offset` and
`length` spans and incomplete warnings when sequence numbers are missing or the
last part filled its record. Time and session alone never join rows.

The agent reads a column only when the server's `sys.fn_get_audit_file` has it
(probed on connect), so an absent or NULL value is omitted from `raw`, never an error.
Microsoft's documentation of the function lists:

| Column | Where |
| --- | --- |
| `sequence_number` | every version |
| `sequence_group_id` | SQL Server 2016 and later |
| `connection_id` | documented for Azure SQL Database and SQL Managed Instance only, but **present on SQL Server 2022**; the agent stores it in `raw` whenever the server returns it |

### Row counts and the batch/access link

SQL Server writes one audit record per audited action/object access and, when
`BATCH_COMPLETED_GROUP` is enabled, one `BATCH_COMPLETED`/`RPC_COMPLETED` per
batch/RPC call; it does not write one record per subquery (subqueries are part
of one statement text). `BATCH_COMPLETED` (category `admin`) and `RPC_COMPLETED` (category `dml`) arrive
when a DBA adds `BATCH_COMPLETED_GROUP` to a database audit specification. Each
carries the full batch/RPC statement (literals included), `affected_rows`,
`response_rows` and `duration_milliseconds` in `raw`; object access events carry
0 in both counts. A long batch split into several rows repeats the same counts in
every row (same `sequence_group_id`), so counts are taken once per group and
never summed.

A batch belongs to the sessions whose current database is the toggled one;
connect-time `SET`/`USE` batches and other applications also produce them (cost:
one event per batch, full statement text). The control plane links an access
event to a batch by the implemented read-time rule: candidates are batches of
the same `connection_id` and `database_name` whose window
`[occurred_at_end - duration - 10 ms, occurred_at_end]` contains the access
`occurred_at`; the candidate with the smallest `occurred_at_end` wins. If more
than one distinct batch has that same smallest end, the link is `ambiguous` (no
numbers, never another session's); if none matches it is `missing`. Stored/file
order never decides a link (same-timestamp BCM rows can be stored before or
after the access row). Split batches share `sequence_group_id` and count once,
never summed. Tables come from the linked access events in order of access, not
from the batch statement. The stored batch rows are hidden from event and
incident lists by default (`include_batches=1` shows them for troubleshooting).

In the grouped event list, a long batch split into rows sharing `sequence_group_id`
is one logical batch parent, and access events whose link resolves to it are
nested as chronological children under that `BATCH_COMPLETED`/`RPC_COMPLETED`
row (the batch's audited statements/actions, never called subqueries).
`ambiguous`/`missing` links stay standalone and are never merged; time and
`session_id` never group rows. A hidden batch row can still serve as parent when
only its matched children match the filter, and list child counts reflect the
filtered children (detail `group` lists every linked child of the batch).

The toggle lives in `row_counts_databases (instance_id, database_name,
  enabled_at, enabled_by)` (`migrations/0038_row_counts_databases.sql`); enabling
requires the instance to collect `dml` and adds `admin` to its categories.

`id` and the unique index on `(instance_id, sequence_no)`
(`control-plane/internal/store/migrations/0001_init.sql`); re-delivered events
therefore count as accepted duplicates rather than errors
(`Store.InsertBatch`).

### Category and action mapping

`sqlserver_map.KNOWN` is the single mapping table; anything not listed is
`CATEGORY_ADMIN` and keeps its raw `action_id` as the action name (or
`UNKNOWN` when the id is empty) (`sqlserver_map.classify`).

| `action_id` | Category | Action name |
|---|---|---|
| `LGIS` | `CATEGORY_LOGIN` | `LOGIN_SUCCEEDED` |
| `LGIF` | `CATEGORY_LOGIN` | `LOGIN_FAILED` |
| `LGO` | `CATEGORY_LOGIN` | `LOGOUT` |
| `CR` | `CATEGORY_DDL` | `CREATE_<kind>` |
| `AL` | `CATEGORY_DDL` | `ALTER_<kind>` |
| `DR` | `CATEGORY_DDL` | `DROP_<kind>` |
| `G`, `GWG` | `CATEGORY_PERMISSION` | `GRANT` |
| `R`, `RWG` | `CATEGORY_PERMISSION` | `REVOKE` |
| `D`, `DWG` | `CATEGORY_PERMISSION` | `DENY` |
| `SL` | `CATEGORY_DML` | `SELECT` |
| `IN` | `CATEGORY_DML` | `INSERT` |
| `UP` | `CATEGORY_DML` | `UPDATE` |
| `DL` | `CATEGORY_DML` | `DELETE` |
| anything else, or no id | `CATEGORY_ADMIN` | raw `action_id` uppercased, or `UNKNOWN` |

`<kind>` comes from `class_type` (`sqlserver_map.OBJECT_KINDS`):

| `class_type` | Kind |
|---|---|
| `U` | `TABLE` |
| `V` | `VIEW` |
| `P`, `PC` | `PROCEDURE` |
| `FN`, `IF`, `TF` | `FUNCTION` |
| `TR` | `TRIGGER` |
| `SC` | `SCHEMA` |
| `DB` | `DATABASE` |
| `LX` | `LOGIN` |
| `US` | `USER` |
| `RL` | `ROLE` |
| `SO` | `SEQUENCE` |
| anything else | `OBJECT` |

### Normalization rules

- `clean()` trims text, and a blank value becomes absent for optional fields;
  `principal` and `session_id` become the empty string instead
  (`sqlserver_map.clean`).
- SQL Server `event_time` has no zone; the agent treats it as UTC
  (`row.event_time.and_utc()`, `sqlserver_map.normalize`).
- Only emitted events consume a `sequence_no`; rows filtered out by category
  still count as delivered (`sqlserver_paging.rs:settle`).
- `statement` is capped in UTF-8 **bytes**, not characters, and the cut moves
  back to the previous character boundary; the marker is appended after the cap,
  so a truncated statement is at most 12,012 bytes (`truncate_statement`). `raw`
  keeps the full statement.
- Exclusion rules are applied by the agent in its SQL query, so an excluded row
  is not read into the platform and never becomes an `AuditEvent`
  (`agent/crates/agent-core/src/exclusions.rs:build_predicates`). SQL Server
  still writes every event, including excluded ones, to the `.sqlaudit` files.

## Inventory messages

`InventoryBatch` is one chunk of a database table-inventory snapshot
(`audit.proto:InventoryBatch`). The agent builds it in
`agent/crates/agent-core/src/sqlserver_inventory.rs`; the server accumulates it
in `ingest.Server.ReportInventory` and replaces the stored snapshot through
`store.ReplaceInventory`.

| Entity.field | Type | Meaning | Values / units | Written by |
|---|---|---|---|---|
| `InventoryBatch.instance_id` | `string` | Instance of the snapshot | Required; constant within a stream | `batch_inventory` |
| `InventoryBatch.database_name` | `string` | Database of the snapshot | Required; constant within a stream | `batch_inventory` |
| `InventoryBatch.tables` | repeated `InventoryTable` | Tables in this chunk | At most 500 per message; a table is never split | `batch_inventory` |
| `InventoryBatch.complete` | `bool` | Marks the final chunk | True only on the last batch, including the single batch of an empty database | `batch_inventory` |
| `InventoryTable.schema_name` | `string` | Schema | From `sys.schemas` | `map_inventory` |
| `InventoryTable.table_name` | `string` | Table | From `sys.tables` | `map_inventory` |
| `InventoryTable.columns` | repeated `InventoryColumn` | Columns, ordered by ordinal then name | — | `map_inventory` |
| `InventoryColumn.name` | `string` | Column name | From `sys.columns` | `map_inventory` |
| `InventoryColumn.ordinal` | `int32` | Position in the table | SQL Server `column_id` (1-based) | `map_inventory` |
| `InventoryColumn.data_type` | `string` | SQL data type | From `sys.types` | `map_inventory` |
| `InventoryColumn.nullable` | `bool` | Nullable | `sys.columns.is_nullable` | `map_inventory` |
| `InventoryColumn.is_computed` | `bool` | Computed column | `sys.columns.is_computed` | `map_inventory` |
| `InventoryColumn.sensitivity_label` | `string` | Native classification label | Empty when none | `map_inventory` |
| `InventoryColumn.sensitivity_information_type` | `string` | Native information type | Empty when none | `map_inventory` |
| `InventoryColumn.sensitivity_rank` | `string` | Native sensitivity rank | Empty when none; SQL Server reports it as text | `map_inventory` |

Rules:

- Only online user databases are read: `database_id > 4 AND state = 0`
  (`USER_DATABASES_SQL`).
- Database and object names and text labels (`sys.databases.name`, schema/table/column
  names, `data_type`, classifications) are read as bounded `varbinary`
  (`nvarchar(128)` → `varbinary(256)` for database names, `nvarchar(256)` →
  `varbinary(512)` for table/column/classification text, `nvarchar(16)` →
  `varbinary(256)` for sensitivity rank) and decoded as UTF-16 leniently, replacing
  invalid code units with U+FFFD. A database row or a database read/parse that still
  fails is isolated to that database (reported as `DatabaseState::Error`; an unreadable
  database-name row reports an empty database name) while the rest of the list and the
  other databases are processed, so `read_all_inventories` returns and the pending
  `read_inventory` order completes `done` instead of staying `received`.
- Classifications come from `<db>.sys.sensitivity_classifications WHERE class = 1`
  and are joined to columns by `(object_id, column_id)`
  (`classifications_sql`, `map_inventory`). A failed classification query logs
  once and sends empty classification fields; it does not fail the snapshot
  (`warn_classification_once`).
- Each `InventoryBatch` must fit both 500 tables and 4 MiB
  (`INVENTORY_BATCH_TABLES`, `INVENTORY_BATCH_BYTES`). A single table, or an
  envelope, that exceeds 4 MiB fails the whole database snapshot with
  `InventoryBatchTooLarge`, and nothing for that database is sent.
- The server caps one snapshot at 50,000 tables and 2,000,000 columns
  (`control-plane/internal/ingest/ingest.go:maxInventoryTables`,
  `maxInventoryColumns`); exceeding either is `ResourceExhausted` and the
  previous snapshot stays.

## Baseline messages

`BaselineBatch` is one chunk of a read-only baseline snapshot
(`audit.proto:BaselineBatch`), built by `agent/crates/agent-core/src/sqlserver_baseline.rs`.
The agent reads at startup and every 6 hours (`BASELINE_INTERVAL`), in this order:
`server_config`, `server_permissions`, `server_roles`, `logins`, `databases`, then
per online database (name order) `db_permissions`, `db_roles`, `db_principals`.

| Entity.field | Type | Meaning | Values / units | Written by |
|---|---|---|---|---|
| `BaselineBatch.instance_id` | `string` | Instance of the snapshot | Required; constant within a stream | `batch_baseline` |
| `BaselineBatch.section` | `string` | Section name | `server_config`, `server_permissions`, `server_roles`, `logins`, `databases`, `db_permissions`, `db_roles`, `db_principals` | `batch_baseline` |
| `BaselineBatch.database_name` | `string` | Database of a `db_*` section | Empty for server-level sections | `batch_baseline` |
| `BaselineBatch.items` | repeated `BaselineItem` | Items in this chunk | At most 500 per message | `batch_baseline` |
| `BaselineBatch.complete` | `bool` | Marks the final chunk | True only on the final batch of the snapshot; an empty snapshot sends one complete `server_config` batch | `batch_baseline` |
| `BaselineItem.key` | `string` | Deterministic row identity | At most 256 UTF-8 bytes; unique per row within section/database | section mappers |
| `BaselineItem.value` | `string` | Row data as compact JSON | At most 1,000 UTF-8 bytes | section mappers |
| `BaselineSummary.items` | `int64` | Items accepted for the snapshot | Count across batches | control plane |

Section item encodings (`sqlserver_baseline.rs`):

| Section | Key | Value JSON fields | Source |
|---|---|---|---|
| `server_config` | option `name` | `value`, `value_in_use`, `is_dynamic`, `is_advanced` (`value`/`value_in_use` may be `null`) | `sys.configurations` |
| `server_permissions` | JSON tuple `[grantee, class, permission, major_id, minor_id]` | `grantee`, `class`, `permission`, `state`, `grantor` (`null` if absent) | `sys.server_permissions` left-joined to `sys.server_principals` |
| `server_roles` | JSON tuple `[role, member]` | `role`, `member` | `sys.server_role_members` |
| `logins` | login `name` | `name`, `type`, `disabled`, `default_database` | `sys.server_principals WHERE type <> 'R'` |
| `databases` | database `name` | `name`, `state`, `trustworthy`, `db_chaining`, `auto_close`, `recovery`, `owner`, `read_only` | `sys.databases` |
| `db_permissions` | JSON tuple `[grantee, class, permission, major_id, minor_id]` | `grantee`, `class`, `permission`, `state`, `grantor` (`null` if absent); optional `schema`, `object`, `column` | `<db>.sys.database_permissions` left-joined to principals and, for `OBJECT_OR_COLUMN`, `<db>.sys.objects`/`schemas`/`columns` |
| `db_roles` | JSON tuple `[role, member]` | `role`, `member` | `<db>.sys.database_role_members` |
| `db_principals` | principal `name` | `name`, `type`, `default_schema`, `owner`, `is_fixed_role` | `<db>.sys.database_principals` |

Rules:

- Permission keys omit `state` and `grantor` so a `GRANT`→`DENY` change is a value
  change of the same item, not a removal plus an addition.
- `db_permissions` values for `OBJECT_OR_COLUMN` rows also carry optional `schema` and
  `object` when `major_id` resolves in `<db>.sys.objects`/`<db>.sys.schemas`, and
  `column` when `minor_id > 0` resolves in `<db>.sys.columns`; a missing object or column
  omits the field instead of failing the snapshot. The key format is unchanged.
- Only databases with `state = 0` (online) are read for `db_*` sections. Every query
  failure aborts the whole snapshot: the agent logs the failure and retries on the next
  6-hour cycle, so partial data is never sent as removed configuration.
- Caps: 50,000 items per snapshot, 500 items per batch, key at most 256 UTF-8 bytes,
  value at most 1,000 UTF-8 bytes. Exceeding a cap aborts the snapshot with a warning;
  keys and values are never truncated (keys stay unique, JSON stays valid).
- An old control plane answering `Unimplemented` is logged once at info and retried
  next cycle; baseline failures never block inventory or event delivery.
- **Cost measured on SQL Server 2022:** about 4,450 rows / 865 KB as JSON (~0.87 MB)
  per snapshot, read once at startup and every 6 hours; `master` permissions dominate
  (`agent/crates/agent-core/src/sqlserver_baseline.rs`). No extra permission is needed
  beyond the agent permissions script.
- **Control-plane storage (migration `0039_baseline.sql`):** `baseline_items`
  (`instance_id`, `section`, `database_name`, `key`, `value`, `updated_at`, PK all
  key columns) holds the current snapshot per instance; a complete stream replaces
  it transactionally. `baseline_changes` (`id`, `instance_id`, `section`,
  `database_name`, `key`, `before`, `after`, `detected_at`) records differences
  against the previous snapshot (`before` NULL = added, `after` NULL = removed);
  the first complete snapshot only seeds it. Retention keeps the latest 5,000
  changes per instance and at most 90 days; items always stay current.
  `alarm_incident_changes` (`incident_id`, `change_id`) records the changes a
  `baseline` alarm incident covers, so resolved changes never count again.
  Malformed keys/values are skipped with a warning and counted, never stored.

## `AuditConfig` and `ExclusionRule`

`FetchConfig` returns what the agent should apply (`audit.proto:AuditConfig`;
`ingest.Server.FetchConfig`).

| Entity.field | Type | Meaning | Values / units | Written by |
|---|---|---|---|---|
| `AuditConfig.instance_id` | `string` | Echo of the request | The authenticated instance | `FetchConfig` |
| `AuditConfig.categories` | repeated `Category` | Categories to audit | Today fixed to `CATEGORY_LOGIN`, `CATEGORY_PERMISSION`, `CATEGORY_DDL` in that order | `FetchConfig` |
| `AuditConfig.exclusions` | repeated `ExclusionRule` | Effective rules (enabled global plus instance) | At most 2000 conditions in total (one SQL parameter each), plus the always-on self-exclusion | `store.EffectiveExclusions` |
| `AuditConfig.config_refresh_seconds` | `int32` | Refresh interval | `60` from the server; the agent clamps to at least 10 s | `FetchConfig`, `clamp_refresh` |
| `ExclusionRule.id` | `string` | Rule identifier | Store id | `FetchConfig` |
| `ExclusionRule.field` | `string` | Column family to test; empty when `conditions` is set | `principal`, `database`, `action`, `object`, `client_host`, `application`, `host_name` | `FetchConfig` |
| `ExclusionRule.pattern` | `string` | Case-insensitive glob | `*` any run, `?` one character; `[*]`, `[?]`, `[[]` are literals; backslash is literal; max 512 characters | Operator setting, stored by the control plane |
| `ExclusionRule.conditions` | repeated `ExclusionCondition` (`field`, `pattern`) | Set for a rule with two or more conditions; all must match | Any number up to the total above; a field may repeat | Operator setting, stored by the control plane |

A condition on a value the row does not have (NULL or blank) never matches.
The exception, unchanged from before conditions existed, is a rule with one
condition on any field but `host_name`: it reads the value as empty text, so
`*` matches it. An action is never absent. A rule with any invalid condition is
ignored whole, and a `host_name` rule is ignored where `fn_get_audit_file` has
no `host_name` column.

The agent translates rules to SQL predicates (`build_predicates`): an
`action` rule also expands canonical names to their `(action_id, class_type)`
pairs, and the agent's own connection (`application_name = "SQL Audit Agent"`,
`SELF_APPLICATION`) is always excluded.

## On-disk records

| Record | Format | Written by |
|---|---|---|
| Buffer | Sequence of `u32` little-endian length + protobuf `AuditEvent`; appends fsynced; ack copies the remainder to `.tmp` and renames it over the file | `DiskBuffer::append`, `DiskBuffer::ack` |
| Cursor | JSON `{version, resume, done, floor, sequence, recovering, files, server_names}` (`files`: the state of each file of the folder; `recovering` is true during a safe recovery pass and defaults false for older cursors) plus the last delivered row (`event_time, file_name, offset, row_seq`, which an older agent reads after a rollback); missing file is a fresh cursor, corrupt file is an error; saved with temp file + rename | `Cursor::save`, `Cursor::load` |

A torn record at the tail of the buffer (crash mid-write) is truncated when the
buffer opens, with a warning (`DiskBuffer::open`).

## Retention

- Buffer records are removed as soon as the server summary accounts for them
  (`DiskBuffer::ack`); the cursor and TLS material stay until an operator
  changes them.
- `audit_events` retention, pruning and backup are owned by
  `docs/features/storage-and-retention/`.
- Inventory rows are replaced per database on every accepted snapshot and are
  not versioned (`ReplaceInventory`); issued-certificate rows are kept by the
  CA registry (`control-plane/internal/store/certificates.go`).

## Several audit paths

`AUDIT_PATH=AUTO` reads one path per folder of the enabled file audits; a `;` list reads
one per pattern. Each path has its own cursor, pending batch and health.

- The paths take turns, one poll each. A path read to its end is asked again after
  `POLL_SECONDS`; one that fails waits for its own backoff (up to 60 s), and one waiting for
  the exclusion rules is asked every second. None holds the others back for longer than one
  poll. The agent sleeps only when no path has work.
- `AUTO` looks for audits again every 5 minutes (every minute after a failed lookup), also
  while every path is idle, on a connection it keeps. A moved folder or a new audit is
  read from then on; only a changed result is logged.
- A path that cannot be opened shows the reason as its error in the console. A path that
  has had no successful poll five minutes after the agent took it shows an informational
  `notice` (`audit_notice`, not `read_error`); a path that is only quiet has been polled
  and shows no such notice.
- A path the lookup no longer finds (folder moved, audit disabled or dropped) is still read
  to its end, also across restarts, and then closed. Its cursor stays: if it comes back it
  continues where it was. While it cannot be read it is retried and shows its error.
- A path removed from an explicit `;` list is an operator's decision and is not read on.
