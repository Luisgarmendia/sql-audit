---
title: Audit ingestion — flows
owner: TBD
sources:
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/sqlserver.rs
  - agent/crates/agent-core/src/sqlserver_inventory.rs
  - agent/crates/agent-core/src/sqlserver_baseline.rs
  - agent/crates/agent-core/src/renewal.rs
  - agent/crates/agent-bin/src/runner.rs
  - control-plane/internal/ingest/**
  - control-plane/internal/store/**
  - control-plane/internal/factory/scripts.go
verified: 1769dc3
status: current
---

# Flows

## Normal event report

The steady-state path: one SQL poll page becomes buffered events, and one
`ReportEvents` call moves the oldest buffered events to the store.

```mermaid
sequenceDiagram
    autonumber
    participant SQL as SQL Server
    participant SRC as SqlServerSource
    participant BUF as DiskBuffer
    participant REP as Reporter
    participant CP as ingest.Server
    participant DB as SQLite store

    SRC->>SQL: poll sys.fn_get_audit_file after cursor
    SQL-->>SRC: audit rows, bounded page
    SRC->>SRC: classify, normalize, assign sequence_no
    SRC->>BUF: append(batch), fsync
    BUF-->>SRC: ok
    SRC->>SRC: commit() saves the cursor
    REP->>BUF: peek(100)
    BUF-->>REP: oldest events
    REP->>REP: fit_batch under 4 MiB
    REP->>CP: ReportEvents(stream) over mTLS
    CP->>CP: identify certificate, check revocation
    loop every event
        CP->>CP: claim check and validation
    end
    CP->>DB: InsertBatch, up to 500 events per transaction
    DB-->>CP: accepted, duplicates, rejected
    CP->>DB: TouchAgent at most every 30 s
    CP-->>REP: ReportSummary accepted, rejected
    REP->>REP: accepted + rejected equals sent?
    REP->>BUF: ack(sent)
    REP->>REP: backoff.reset()
    opt every 30 s (Heartbeat) or 60 s (FetchConfig)
        REP->>CP: Heartbeat or FetchConfig
        CP-->>REP: HeartbeatResponse or AuditConfig
    end
```

Details and failure handling:

- The SQL page is bounded by `SQL_BATCH_SIZE` (1000 rows,
  `agent/crates/agent-bin/src/runner.rs`); a full page is followed immediately
  by another poll, an empty page sleeps `POLL_SECONDS` (default 5 s)
  (`SqlServerSource::next_batch`).
- Rows outside the selected categories still advance the cursor; only emitted
  events consume a `sequence_no` (`sqlserver_paging.rs:settle`). Exclusion rules
  are ANDed into the SQL, so excluded rows are not read into the platform; SQL
  Server still writes them to the `.sqlaudit` files. The conditions of one rule
  are ANDed inside its negation. Rules SQL Server cannot run are left out and
  their events delivered; see
  `docs/features/noise-exclusions/README.md`, "Rules SQL Server cannot run"
  (`sqlserver_paging.rs:read_fitting`). The reduced set is retried in full 10
  minutes after degrading, then doubling to at most 60 minutes; a rule change or
  startup tries the full set at once, success clears the degraded state, and
  the warning text goes in `AuditHealth.degraded_message` (warning-level
  `exclusions_degraded`, not `last_error_*`/critical `read_error`). The
  heartbeat also reports folder coverage and per-file delivered rows since the
  agent started (at most 200 files per path, busiest/newest first) for
  reconciliation; see [Data](data.md#coverage-delivered-progress-and-degraded-exclusions).
- Startup never polls without the rules the agent last knew
  (`SharedExclusions::wait_first`, `SqlServerSource::await_first_rules`). The
  first poll waits for the first successful `FetchConfig`, bounded by 30 s. If
  none succeeded, it uses the rules persisted in `exclusions.json` (next to the
  buffer, in the agent data directory). With neither a fetch nor a persisted
  file it does not poll and keeps waiting; waiting never touches the cursor, so
  no audit row is skipped. The log line `first SQL poll starts with these
  exclusion rules` carries `rule_source` = `fetched` or `persisted`; `waiting`
  is logged (warn) while there are no rules at all.
- `exclusions.json` (`{"rules":[{"id","field","pattern","conditions"}]}`, `conditions` only on
  rules with several) is rewritten
  atomically (temporary `exclusions.json.tmp`, then rename) every time a
  received rule set differs from the previous one, and also when the file does
  not hold the current set yet. A missing or corrupt file counts as no
  persisted rules and is logged; the next successful fetch replaces it.
- `Source::commit` persists the cursor only after the buffer append succeeded
  (`runner::collect`, `Cursor::save`). A crash between the two replays the batch
  (see below).
- `Reporter::flush_once` sends at most `BATCH_SIZE` (100) events, further capped
  by the 4 MiB encoded budget; the first event is always included
  (`fit_batch`). A batch whose `accepted + rejected` does not equal the number
  sent returns `ClientError::SummaryMismatch` and is **not** acked.
- Rejected events are acked too, so the queue cannot be blocked by an event the
  server will never accept (`Reporter::flush_once`).
- A `ReportEvents` error, a mismatched summary or a buffer error ends the
  session; `Reporter::run` reconnects with backoff and the events stay buffered.
- A store failure returns `Internal` and fails the stream
  (`ingest.Server.ReportEvents`); a certificate revoked mid-stream fails the
  next batch flush with `PermissionDenied` (`ingest.checkCert`).

## Offline buffering and backpressure

While `controld` or the network is down, the agent keeps collecting into the
bounded buffer. When it is full, collection stops and retries instead of
dropping events.

```mermaid
sequenceDiagram
    autonumber
    participant SRC as SqlServerSource
    participant BUF as DiskBuffer
    participant REP as Reporter
    participant CP as controld

    REP->>CP: connect
    CP-->>REP: transport or RPC error
    REP->>REP: backoff 1 s, 2 s, ... 60 s
    SRC->>BUF: append(next batch)
    BUF-->>SRC: Full, nothing written
    SRC->>SRC: hold the batch, cursor not committed
    loop every 500 ms until shutdown
        SRC->>BUF: retry append
    end
    REP->>CP: reconnect succeeds
    REP->>BUF: peek(100)
    REP->>CP: ReportEvents
    CP-->>REP: ReportSummary
    REP->>BUF: ack(sent), room freed
    SRC->>BUF: append(held batch)
    SRC->>SRC: commit() the cursor
```

- `DiskBuffer::append` rejects the whole batch with
  `BufferError::Full { needed, available }` and writes nothing; the collector
  logs `buffer full; applying backpressure` and retries every 500 ms
  (`runner::collect`).
- A batch larger than the whole capacity is `BufferError::TooLarge`, which
  ends the collector task instead of retrying (`runner::collect` returns the
  error); the process itself keeps running until shutdown is requested (see
  [states](states.md#findings)).
- The SQL cursor stays at the last committed position, so SQL Server keeps the
  rows available, but the audit rolls over (`MAXSIZE` 256 MB,
  `MAX_ROLLOVER_FILES` 50 by default,
  `control-plane/internal/factory/scripts.go`) and a long stall can outlive
  the retained files. The buffer size is `BUFFER_MAX_MB` (64 MiB by default,
  `agent/crates/agent-bin/src/config.rs`).

## Replay after a crash between append and commit

The buffer is durable before the cursor moves, and event ids are deterministic,
so a replay is deduplicated instead of duplicated.

```mermaid
sequenceDiagram
    autonumber
    participant SRC as SqlServerSource
    participant BUF as DiskBuffer
    participant CP as ingest.Server
    participant DB as SQLite store

    SRC->>BUF: append(batch), fsync
    Note over SRC: crash before commit()
    SRC->>SRC: restart, load the previous cursor
    SRC->>BUF: append(same rows, same sequence numbers)
    SRC->>CP: ReportEvents
    CP->>DB: INSERT ... ON CONFLICT DO NOTHING
    DB-->>CP: duplicate by id or instance_id + sequence_no
    CP-->>SRC: accepted includes duplicates
```

`normalize` sets `id = <instance_id>-<sequence_no>` and the sequence comes from
the cursor, so a replayed row keeps its id (`sqlserver_map::normalize`). The
buffer holds both copies and both are reported; the store's primary key on `id`
and unique index on `(instance_id, sequence_no)` make the second insert a no-op
(`Store.InsertBatch`), and the server counts it as accepted
(`ingest.Server.ReportEvents`). The buffer's `ack` is also atomic (temp file +
rename), so a crash during ack leaves either the old or the new buffer, never a
mix (`DiskBuffer::ack`).

## Inventory report

Inventory reuses the event channel: `Reporter::report_inventory` runs on the
same mTLS connection right after the first config/heartbeat cycle and then every
6 hours (`INVENTORY_INTERVAL`).

```mermaid
sequenceDiagram
    autonumber
    participant REP as Reporter
    participant SQL as SQL Server
    participant CP as ingest.Server
    participant DB as SQLite store

    REP->>SQL: connect, 30 s timeout
    REP->>SQL: online user databases
    loop each database
        REP->>SQL: tables, columns and types
        REP->>SQL: sys.sensitivity_classifications
        alt classification query fails
            REP->>REP: warn once, empty classification fields
        end
        REP->>REP: map_inventory, batch_inventory
        REP->>CP: ReportInventory(stream InventoryBatch)
        CP->>CP: validate ids, caps, complete flag
        CP->>DB: ReplaceInventory, one transaction
        DB-->>CP: ok
        CP-->>REP: ReportInventorySummary
    end
```

Failure handling:

- A read failure for one database is logged with the database name and the
  other databases continue (`read_all_inventories`,
  `Reporter::report_inventory`).
- A database whose table or envelope exceeds 4 MiB is not sent at all
  (`InventoryBatchTooLarge`); the next cycle retries it.
- An RPC error or the 30 s timeout (`INVENTORY_TIMEOUT`) is logged and retried
  on the next 6-hour cycle. `Unimplemented` is logged once at info level and
  skips the rest of the cycle (`InventoryState.unimplemented_logged`).
- The server replaces the snapshot only after a `complete` final batch
  (`ingest.Server.ReportInventory`, `store.ReplaceInventory`); any error or an
  incomplete stream leaves the previous snapshot untouched.

## Baseline report

Baseline reuses the same mTLS channel and cadence as inventory:
`Reporter::report_baseline` runs right after `report_inventory` at startup and then
every 6 hours (`BASELINE_INTERVAL`). The read is read-only with the agent login.

```mermaid
sequenceDiagram
    autonumber
    participant REP as Reporter
    participant SQL as SQL Server
    participant CP as ingest.Server

    REP->>SQL: connect, 30 s timeout
    REP->>SQL: sys.configurations, sys.server_permissions, sys.server_role_members, server principals
    REP->>SQL: sys.databases
    loop each online database
        REP->>SQL: database_permissions, database_role_members, database_principals
    end
    alt any query fails or a cap is exceeded
        REP->>REP: warn, send nothing, retry next cycle
    else complete snapshot
        REP->>CP: ReportBaseline(stream BaselineBatch <= 500 items)
        CP-->>REP: BaselineSummary items (or Unimplemented)
    end
```

Failure handling:

- Any SQL query or connection failure aborts the whole snapshot, so missing data is
  never reported as removed; it is logged and retried on the next 6-hour cycle.
- A snapshot over 50,000 items, or an item whose key exceeds 256 UTF-8 bytes or value
  exceeds 1,000 bytes, is not sent; nothing is truncated, and the cycle logs a warning.
- Batches carry one section/database each in deterministic order and at most 500 items;
  only the final batch has `complete=true`.
- `Unimplemented` from an older control plane is logged once at info and retried next
  cycle. Baseline failures never stop inventory or event flushing.
- The control plane (`ingest.Server.ReportBaseline` → `store.ReplaceBaseline`)
  rejects an unknown section, a missing database for `db_*`, a server-level
  database name, a batch after `complete`, items over the snapshot/key/value
  caps (`ResourceExhausted`) and an incomplete stream (`InvalidArgument`); in
  every case the previous snapshot stays untouched. Malformed items are skipped
  with a warning and counted. On a complete stream the snapshot replaces
  `baseline_items` in one transaction and records additions, value changes and
  removals in `baseline_changes` only when the instance already had a snapshot,
  then applies retention (latest 5,000 changes per instance and at most 90 days).

## Coverage health, reconciliation and integrity seals

- **Heartbeat storage.** `ingest.Heartbeat` replaces the agent's
  `agent_audit_health` rows including the coverage fields and `degraded_message`
  (stored apart from `last_error_*`), and replaces the instance's
  `agent_file_counts` from the merged `file_progress` (cap 200 distinct files,
  empty names and zero rows skipped). Empty `file_progress` clears the instance
  counts; old agents without it leave no rows.
- **Health evaluation.** `health.Evaluate` adds warning `exclusions_degraded` with
  `degraded_message` as its exact message, and coverage reasons from the newest
  active path (`coverage_at_risk` at half the coverage window, critical
  `coverage_exceeded` at the full window), also while offline using last known
  values. A degraded message never suppresses other reasons and never becomes
  `read_error`.
- **Reconciliation.** `GET /api/integrity/reconciliation?instance_id=` compares
  each reported file's delivered rows with stored `audit_events` whose
  `raw.file_name` matches and whose `received_at` is at or after the newest stored
  `agents.started_at`; if no agent start is stored it counts all stored events of
  the file. Counts cover only reported files (cap 200, in-memory since agent
  start); buffered-but-unsent rows appear as delivered-only until sent.
- **Seals.** Every ~15 minutes `controld` seals missing completed UTC hours per
  instance with stored events (at most 24 hours per instance per run) into
  `integrity_seals`: events ordered by `sequence_no`, canonical event hash over
  `id, sequence_no, received_at, occurred_at, instance, database, category, action,
  principal, success, raw`, and seal hash `SHA-256(prev_hash || concatenated event
  hashes)` chained from the previous seal (32 zero bytes for the first). Empty
  hours are skipped and the open hour is never sealed. `POST /api/integrity/seal`
  seals a closed range on demand (admin, idempotent); `GET /api/integrity/seals`
  lists/exports JSON (viewer); `GET /api/integrity/verify` recomputes and reports
  count, hash and previous-hash mismatches, detecting events changed, removed or
  added after sealing. Export seals off-site because deleting events or rebuilding
  the database breaks verification against them.

## Row counts link (read time)

Row counts are not a separate ingestion path: SQL Server writes
`BATCH_COMPLETED` / `RPC_COMPLETED` rows (same audit files), the agent stores
them with `connection_id`, `affected_rows`, `response_rows`,
`duration_milliseconds`, `file_name`, `audit_file_offset`, `sequence_number` and
`sequence_group_id` in `raw`, and the control plane computes the link when an
event is read.

```mermaid
sequenceDiagram
    autonumber
    participant UI as Event list / detail
    participant API as controld API
    participant DB as Store
    UI->>API: GET /api/events (default hides batches; grouped=1 returns logical groups)
    API->>DB: QueryEvents (hidden action filter) or QueryEventGroups
    API->>DB: AnnotateEventQueryResults(page)
    DB->>DB: load batches for enabled databases, same connection_id + database_name
    DB->>DB: candidates same connection_id + database_name and window contains access time; smallest occurred_at_end wins; tie ambiguous
    alt unique batch
        DB-->>API: rows_returned, rows_affected, duration_ms
        API-->>UI: query_rows, query_ms
    else none or more than one candidate
        DB-->>API: unlinked missing | ambiguous
        API-->>UI: query_unlinked: true (no number)
    end
    UI->>API: GET /api/events/{id}
    API->>DB: EventParts + EventGroupForEvent + QueryResultForEvent
    DB->>DB: linked access events of that batch -> tables in access order
    API-->>UI: query_result {rows_returned, rows_affected, duration_ms, tables, batch_id, batch_occurred_at}, parts (offset/length), group
```

- Only access events of a database with row counts enabled get the derived
  fields. A database without the toggle has neither `query_rows`/`query_ms` nor
  `query_unlinked`, and the detail has no `query_result`.
- A split batch (rows sharing `sequence_group_id`) is one batch: its repeated
  counts are read once, never summed. `tables` are the linked access events'
  `schema.name` in order of access, never derived from the batch text.
- The link uses candidates of the same `connection_id` and `database_name`
  whose window `[occurred_at_end - duration - 10 ms, occurred_at_end]` contains
  the access `occurred_at`; the candidate with the smallest `occurred_at_end`
  wins. More than one distinct batch at that same smallest end is `ambiguous`;
  no batch matching is `missing`. Stored/file order never decides. `session_id`
  is never used (reused across connections) and a different connection's
  numbers are never shown.
- BATCH_COMPLETED_GROUP records every batch/RPC call of sessions whose current
  database is the toggled one, including connect-time `SET`/`USE` batches and
  other applications, and keeps the full statement with literals. Batch rows are
  hidden from event and incident lists by default (`include_batches=1` shows
  them for troubleshooting) and stay stored as the alert source.
- For a `rows_over` (massread) rule, split batch parts count once per
  `sequence_group_id`; the incident stores the batch rows but its related events
  and breakdown list the access events linked to those batches, and its event
  count follows that view.
- **Grouped reads.** `GET /api/events?grouped=1` calls `QueryEventGroups`: it
  loads the filtered rows, collapses split statement runs (`statementRuns`, one
  item with joined SQL and incomplete warnings), loads a bounded batch context
  (2000 batch rows per instance/database from oldest matched time), links
  access rows with the rule above and returns one `parent` item per linked
  batch with chronological child summaries (up to 100 returned, `children_total`
  keeps the real count) or a standalone item. Groups are ordered by latest
  matched occurrence and paginated by group so a group never splits across
  pages. Hidden batch rows can be parents; ambiguous/missing links stay
  standalone; `session_id` is never a grouping key. The detail also returns the
  event's `split_part`, reconstructed `joined_statement`, bounded `parts` with
  UTF-8 byte `offset`/`length`, and a `group` object (`parent`, `child` or
  `standalone`, with its children).

## Certificate renewal

Renewal runs inside an established session, at most once per 24-25 h, when the
local certificate has 30 days or less left (`RENEWAL_WINDOW`,
`RENEWAL_CHECK_INTERVAL`, `RENEWAL_CHECK_JITTER`).

```mermaid
sequenceDiagram
    autonumber
    participant REP as Reporter
    participant FS as TLS files
    participant CP as ingest.Server
    participant CA as internal CA
    participant DB as certificate registry

    REP->>FS: read client.crt
    REP->>REP: parse identity and not_after
    alt more than 30 days remain
        REP->>REP: schedule next check
    else 30 days or less
        REP->>REP: generate ECDSA P-256 key and CSR
        REP->>CP: RenewCertificate(csr_pem)
        CP->>CP: identity from the presented certificate
        CP->>CA: IssueClientCertFromCSR(identity, CSR)
        CA->>CA: validate CSR and sign
        CA->>DB: RecordRenewedClientCert
        alt revoked or rate limited
            DB-->>CA: error
            CA-->>CP: error
            CP-->>REP: PermissionDenied or ResourceExhausted
            REP->>REP: keep the old pair, retry in 24-25 h
        else recorded
            DB-->>CA: ok
            CA-->>CP: certificate and chain
            CP-->>REP: certificate_pem, chain_pem, not_after_unix
            REP->>REP: validate identity, SAN, SPKI, not_after
            REP->>FS: stage and rename key, certificate, CA chain
            REP->>REP: schedule next check in 24-25 h
        end
    end
```

- The identity is taken only from the presented certificate, never from the
  CSR (`ingest.Server.RenewCertificate`). An invalid CSR fails before anything
  is recorded, with `InvalidArgument` and `invalid certificate request`
  (`invalidRenewalRequest`).
- The registry enforces one renewal per identity per 24 hours in a
  `BEGIN IMMEDIATE` transaction and refuses revoked identities
  (`RecordRenewedClientCert`). A rate-limited call is logged as
  `renewal_rate_limited` and retried at the next check.
- The response is validated against the identity and the newly generated key
  before anything is installed: CN, URI SAN, public key and `not_after_unix`
  must match (`validate_renewal_response`).
- Installation stages key, certificate and (when it differs) the CA chain, then
  renames them; a failed rename restores the previous files
  (`install_renewal`, `install_blocking`).
- A timeout is 30 s (`RENEWAL_TIMEOUT`); any failure keeps the old pair and is
  logged by category only, never with key material (`log_renewal_error`).
- Renewal cannot rescue an already expired certificate: the mTLS handshake
  happens before the renewal check (see [states](states.md#findings)).
