---
title: Audit ingestion
owner: TBD
sources:
  - proto/audit/v1/audit.proto
  - agent/crates/agent-core/src/**
  - agent/crates/agent-bin/src/**
  - control-plane/internal/ingest/**
  - control-plane/internal/store/**
  - docs/images/audit-ingestion-flow.svg
verified: db5df24
status: current
---

# Audit ingestion

Audit ingestion is the path from a SQL Server Audit record to a stored row in
the control plane: the agent collects, normalizes, buffers and reports; `controld`
authenticates, validates and stores. The agent pipeline is
`Source -> DiskBuffer -> Reporter` (`agent/crates/agent-core/src/lib.rs:1-3`).
The shared wire contract is documented in [the gRPC audit API](../../api/grpc-audit.md).

![Audit ingestion flow — SQL Server audit files to controld](../../images/audit-ingestion-flow.svg)

Figure — Audit ingestion flow: SQL Server audit files → agent source and disk buffer → mTLS reporting → controld ingest and SQLite storage.

## What it does

- **Collects** SQL Server Audit rows after a persisted cursor: `SqlServerSource`
  polls `sys.fn_get_audit_file` in the order of the files (file creation time,
  `audit_file_offset`) and skips rows outside the configured categories without
  losing their position (`agent/crates/agent-core/src/sqlserver_paging.rs`; see
  [Reading without losing rows](data.md#reading-without-losing-rows)).
  Each file of the folder has its own position, so two audits can share a folder
  (SQL Server 2017+ with `VIEW SERVER STATE`; see
  [Files of the folder](data.md#files-of-the-folder) for the fallback).
  `MockSource` produces synthetic events for development
  (`agent/crates/agent-core/src/mock.rs`).
- **Normalizes** each row into the canonical `audit.v1.AuditEvent`:
  `sqlserver_map::normalize` promotes SQL Server columns, turns blank optional
  values into absent fields, caps `statement` at 12,000 UTF-8 bytes and maps
  `action_id` / `class_type` to a category and action name
  (`agent/crates/agent-core/src/sqlserver_map.rs:normalize`). The fields and the
  mapping table are in [data](data.md).
- **Buffers** events in a durable FIFO file: each record is a `u32` little-endian
  length plus the protobuf event, appends are fsynced, and a batch that does not
  fit is rejected whole (`agent/crates/agent-core/src/buffer.rs:DiskBuffer`).
- **Reports** up to 100 events per `ReportEvents` call (`BATCH_SIZE`,
  `agent/crates/agent-bin/src/runner.rs`), splitting the batch to stay within
  the 4 MiB gRPC budget; a single oversized first event is still sent alone
  (`fit_batch`, `agent/crates/agent-core/src/client.rs`).
- **Acknowledges** only when the server summary accounts for the whole batch;
  the ack removes those events from the buffer (`Reporter::flush_once`,
  `agent/crates/agent-core/src/client.rs`).
- **Receives and stores** events in `ingest.Server.ReportEvents`: it verifies
  the mTLS identity, validates each event, writes batches of 500 in one
  transaction with duplicate tolerance, and returns `ReportSummary`
  (`control-plane/internal/ingest/ingest.go:Server.ReportEvents`).
- **Stores row counts per database**: `BATCH_COMPLETED` / `RPC_COMPLETED`
  events keep the real counts and batch text in `raw`; the control plane links
  them to access events at read time for databases enabled in
  `row_counts_databases` (see [Row counts](#row-counts)).
- **Groups stored events for reading**: SQL Server writes one audit row per
  audited action/object access and (when batch auditing is enabled) one
  `BATCH_COMPLETED`/`RPC_COMPLETED` per batch/RPC, not one per subquery; long
  statements span several rows sharing `sequence_group_id`. At read time the
  control plane collapses split statement runs (`statementRuns`) and groups
  linked access events under their logical batch for the grouped list and
  detail, never by time+session alone (see [Row counts](#row-counts) and
  [Audit log](../audit-log/README.md#logical-query-grouping-and-full-sql)).
- **Keeps the session current**: `Heartbeat` every 30 s
  (`agent/crates/agent-core/src/client.rs:HEARTBEAT_INTERVAL`), `FetchConfig`
  for exclusion rules every 60 s (`ingest.go:configRefreshSeconds`, clamped by
  `agent/crates/agent-core/src/exclusions.rs:clamp_refresh`), a 6-hourly
  inventory snapshot
  (`agent/crates/agent-core/src/sqlserver_inventory.rs:INVENTORY_INTERVAL`),
  a baseline snapshot at startup and every 6 hours
  (`agent/crates/agent-core/src/sqlserver_baseline.rs:BASELINE_INTERVAL`) and
  certificate renewal when 30 days or less remain
  (`agent/crates/agent-core/src/renewal.rs:RENEWAL_WINDOW`). Each heartbeat
  also carries per-path coverage (file count, oldest creation, total bytes,
  configured max size and rollover), per-file delivered rows since start (up
  to 200 files per path, busiest/newest first) and `degraded_message` for
  reduced exclusion rules (warning-level, retried in full after 10 minutes,
  doubling to 60 minutes); see
  [Data](data.md#coverage-delivered-progress-and-degraded-exclusions).
- **Stores resilience state**: every heartbeat replaces the path's coverage
  fields and `degraded_message` in `agent_audit_health` (migration 0040; degraded
  never sets `last_error_*`) and replaces the instance's `agent_file_counts` from
  `file_progress` (cap 200 distinct files). `controld` health evaluates
  `exclusions_degraded`, `coverage_at_risk` and `coverage_exceeded`; the
  reconciliation endpoint compares delivered vs stored events per file; a
  background job seals completed UTC hours into `integrity_seals` with a
  SHA-256 chain (export/verify endpoints). Details in
  [Agent audit health](../agents/README.md) and [HTTP API](../../api/http.md).

Use cases:

- A DBA runs the agent on a SQL Server host and the audit trail becomes
  queryable in the [audit log](../audit-log/README.md).
- A security admin adds an exclusion rule; the agent fetches it and stops
  reading the matching rows (SQL Server still writes them to the `.sqlaudit`
  files) (`agent/crates/agent-core/src/exclusions.rs:build_predicates`).
- An operator sees the database inventory after the agent's next 6-hour cycle
  (`docs/features/inventory-tracking/`).
- An administrator turns on row counts for a database, runs the generated
  script and sees the real rows and duration linked to each access event.
- An agent whose certificate approaches expiry renews it over its existing
  connection (see [states](states.md) and [flows](flows.md)).

Who uses it:

| Actor | What it does | Where |
|---|---|---|
| Agent (`agent-bin`) | Runs on the SQL Server host; the only SQL Server reader | `agent/crates/agent-bin/src/main.rs` |
| `controld` ingest server | Authenticates and stores agent traffic | `control-plane/internal/ingest/ingest.go` |
| DBA / operator | Installs the agent, sets `agent.conf`, reads the agent log | [Configuration](../../operations/config.md) |
| Audit-log consumer | Reads the stored events through the HTTP API and UI | [HTTP API](../../api/http.md) |

## Components (C4 level 3)

```mermaid
flowchart TB
    subgraph dbsrv["Database server host"]
        sql[["SQL Server<br/>audit files and sys catalogs"]]
        certs[("client.crt<br/>client.key<br/>ca.crt")]
        subgraph agent["Agent process (agent-bin over agent-core)"]
            src["SqlServerSource / MockSource"]
            map["sqlserver_map<br/>classify + normalize"]
            buf[("DiskBuffer<br/>audit-buffer.dat")]
            cur[("Cursor file<br/>audit-buffer.dat.cursor")]
            rep["Reporter"]
            inv["Inventory reader"]
            base["Baseline reader"]
            ren["Renewal module"]
        end
    end
    subgraph cphost["Control-plane host"]
        srv["ingest.Server"]
        rpc["ReportEvents · ReportInventory · ReportBaseline<br/>FetchConfig · Heartbeat<br/>RenewCertificate"]
        st[("Store (SQLite)")]
        ca["Internal CA"]
    end
    sql -->|"fn_get_audit_file, sys.*"| src
    src --> map --> buf --> rep
    src --> cur
    rep -->|"gRPC + mTLS"| srv
    srv --> rpc
    rpc --> st
    rpc -->|"renewal only"| ca
    ca -->|"issues agent certificate"| certs
    ren --> certs
    rep --> ren
    rep -.->|"every 6 h"| inv
    inv -->|"read-only"| sql
    rep -.->|"startup + every 6 h"| base
    base -->|"read-only"| sql
```

| Component | Responsibility | Code |
|---|---|---|
| `SqlServerSource` | Poll audit files after the cursor, apply category and exclusion filters, emit normalized events, persist the position on commit | `agent/crates/agent-core/src/sqlserver.rs` |
| `MockSource` | Deterministic synthetic event source for development and tests | `agent/crates/agent-core/src/mock.rs` |
| Normalizer | `action_id` / `class_type` mapping, field promotion, statement truncation | `agent/crates/agent-core/src/sqlserver_map.rs` |
| `DiskBuffer` / `AsyncBuffer` | Durable FIFO with fsync, atomic ack, torn-tail recovery and backpressure | `agent/crates/agent-core/src/buffer.rs` |
| Cursor | Persisted read position and per-instance sequence counter | `agent/crates/agent-core/src/sqlserver_cursor.rs` |
| `Reporter` | mTLS channel, heartbeat, config refresh, batched `ReportEvents`, ack, inventory, baseline and renewal scheduling | `agent/crates/agent-core/src/client.rs` |
| Renewal module | Parse the local certificate, generate a key and CSR, validate the response, install the new pair atomically | `agent/crates/agent-core/src/renewal.rs` |
| Inventory reader | Enumerate online user databases, tables, columns and native classifications; batch for gRPC | `agent/crates/agent-core/src/sqlserver_inventory.rs` |
| Baseline reader | Read server configuration, permissions, roles, logins and database options/principals; batch for gRPC | `agent/crates/agent-core/src/sqlserver_baseline.rs` |
| Collector | Moves source batches into the buffer and commits the source position only after a durable append | `agent/crates/agent-bin/src/runner.rs:collect` |
| `ingest.Server` | gRPC `AuditService`: identity and revocation checks, event validation, inventory accumulation, config, heartbeat, renewal | `control-plane/internal/ingest/ingest.go`, `control-plane/internal/ingest/tls.go`, `control-plane/internal/ingest/renewal.go` |
| Store | Event insertion with dedup, agent liveness, inventory replacement, certificate registry | `control-plane/internal/store` |

## Depends on / used by

- **Uses** SQL Server: only the agent connects (`TcpStream` to
  `SQL_HOST:SQL_PORT`, default `localhost:1433`, Windows or SQL authentication,
  `agent/crates/agent-core/src/sqlserver.rs:SqlConnection`).
- **Uses** `controld`'s mTLS gRPC endpoint (`CONTROLD_ADDR`, default
  `https://127.0.0.1:50051`,
  `agent/crates/agent-bin/src/config.rs:DEFAULT_CONTROLD_ADDR`). The agent
  refuses a non-`https://` endpoint (`ClientError::InsecureEndpoint`); the
  server requires a verified client certificate unless it was started with the
  development-only insecure switch (`control-plane/internal/ingest/tls.go:ServerTLS`,
  `ingest.AllowInsecure`).
- **Uses** the local filesystem: the buffer (`BUFFER_PATH`, default
  `audit-buffer.dat`), the cursor next to it (`<buffer>.cursor`,
  `agent/crates/agent-bin/src/runner.rs:sql_source_config`) and the TLS files
  (`client.crt`, `client.key`, `ca.crt` by default).
- **Uses** the internal CA that issues the agent certificate and the server
  certificate (`control-plane/internal/ca`, wired at
  `control-plane/cmd/controld/main.go:run`).
- **Used by** the [audit log](../audit-log/README.md) and its API, the
  instance and agent views (`docs/features/instances-and-certificates/`), the
  inventory views (`docs/features/inventory-tracking/`), the reconciliation and
  integrity seal endpoints (`GET /api/integrity/*`) and the dashboard's agent
  counters, which derive online state from `last_seen_at`
  (`control-plane/internal/api/handler.go:isAgentOnline`).
- `CONTROLD_ADDR` must match the address `controld` advertises; both defaults
  and their overrides are in [Configuration](../../operations/config.md).

## Baseline snapshot

At startup and every 6 hours the agent reads a read-only baseline of the instance
and streams it with `ReportBaseline` (`agent/crates/agent-core/src/sqlserver_baseline.rs`).
It uses the same agent login and needs no permission beyond `agent-permissions`.

| Section | `database_name` | Rows (SQL Server 2022 probe) |
|---|---|---|
| `server_config` | empty | `sys.configurations` (97) |
| `server_permissions` | empty | `sys.server_permissions` joined to principals (33) |
| `server_roles` | empty | `sys.server_role_members` (4) |
| `logins` | empty | `sys.server_principals` logins (34) |
| `databases` | empty | `sys.databases` (6) |
| `db_permissions` | each online database | `sys.database_permissions` (master 2,611, msdb 618, user DBs ~230) |
| `db_roles` | each online database | `sys.database_role_members` |
| `db_principals` | each online database | `sys.database_principals` |

- **Cost measured on SQL Server 2022:** about 4,450 rows / 865 KB as JSON (about
  0.87 MB) for the whole snapshot; `master` permissions dominate. It runs once at
  startup and every 6 hours, using one 30 s-bounded connection.
- **Limits:** batches carry at most 500 items; a snapshot is capped at 50,000 items,
  keys at 256 UTF-8 bytes and values at 1,000 UTF-8 bytes. Exceeding a cap aborts that
  snapshot with a log entry, with no truncation, and retries on the next cycle.
- **Consistency:** any query failure aborts the whole snapshot, so missing data is
  never reported as removed. The control plane replaces the stored snapshot only when
  the stream completes (`complete=true` on the final batch only).
- **Compatibility:** an older control plane answering `Unimplemented` is logged once
  at info and retried next cycle; baseline failures never block inventory or event
  delivery.
- **Control plane:** `ingest.Server.ReportBaseline` authenticates the instance per
  stream, validates the known sections, database name, caps and `complete`; an
  incomplete or invalid stream leaves the previous snapshot untouched. A complete
  snapshot replaces `baseline_items` transactionally and records differences in
  `baseline_changes` (the first snapshot only seeds it; retention latest 5,000
  changes per instance and at most 90 days). Malformed items are skipped and
  counted in a warning. `GET /api/baseline` and `GET /api/baseline/changes` expose
  the snapshot and changes with rollback hints; the `baseline` alarm template
  evaluates uncovered changes (`alarm_incident_changes`) and lists them in the
  incident detail `changes`.

## Row counts

`GET/PUT /api/row-counts` toggles row counts per database (`row_counts_databases`);
`GET /api/row-counts/script` returns the idempotent T-SQL the DBA runs in the
target database (`USE [db]`, verify server audit `SqlAuditPlatform` (THROW
50001/50004 when missing/not visible); if `SqlAuditPlatform_DB` exists bound to
a NULL or previous audit, switch it `STATE = OFF` when enabled and drop it;
reuse the specification bound to the audit or create `SqlAuditPlatform_DB`,
`STATE = OFF`, add `BATCH_COMPLETED_GROUP` only when missing, `STATE = ON`).
Enabling requires the instance to collect `dml` (access events and `RPC_COMPLETED` need it; dml is not
added automatically because it audits all DML of every database) and adds
`admin` (needed for `BATCH_COMPLETED`). The SQL group stays if the toggle is
disabled until the DBA removes it.

**Cost:** BATCH_COMPLETED_GROUP records one event per batch and one per RPC call
for every session whose current database is the toggled one, including
connect-time `SET`/`USE` batches and other applications; the statement keeps
the full text with literal values.

**Link limits:** access events have no link by `session_id` (it is reused across
connections); the read-time link uses the verified rule: same `connection_id`
and `database_name`, candidate batches whose window `[batch_end - duration_ms -
10 ms, batch_end]` contains the access `occurred_at`, and the candidate with
the smallest `batch_end` wins. Candidates exclude session-control-only batches: only when
the first keyword is `SET`, `USE` or `WAITFOR` and no other statement/command
keyword appears anywhere outside strings/comments (a multi-line batch without
semicolons such as `SET NOCOUNT ON\nSELECT ...` or `WAITFOR ...\nSELECT ...` is
a real candidate). On a tie among distinct batches at
that smallest `batch_end`, a unique batch whose statement contains the
normalized access statement (trimmed, case-insensitive, whitespace collapsed)
wins; otherwise the link is `ambiguous`; no batch matching is `missing`. Stored
or audit-file order never decides a link (same-timestamp BCM rows can be stored
before or after the access row). Split batches share `sequence_group_id` and
repeat the counts: they count once, never sum. Tables are taken from the linked
access events (`schema.name`, in order of access), not from the batch statement.
If no batch matches (`missing`) or more than one is a candidate (`ambiguous`),
the console shows `No se pudo determinar a qué lote corresponde` and never
another session's numbers. Batch/RPC_COMPLETED rows stay stored but are hidden
from event and incident lists by default (`include_batches=1` shows them for
troubleshooting).

**Grouped reads:** `GET /api/events?grouped=1` pages logical query groups
(newest matched occurrence first). Split statement runs collapse into one row
with the joined full SQL (and incomplete warnings when parts are missing), and
access events confidently linked to a batch appear as expandable `children`
under one `BATCH_COMPLETED`/`RPC_COMPLETED` `parent` row (the audited
statements/actions of that batch, not "subqueries"). `ambiguous`/`missing`
links stay standalone and are never merged; `session_id` and time alone never
group rows. A hidden batch row can still be the parent when only its linked
children match the filter, and the list's child count reflects matched children
only. Detail (`GET /api/events/{id}`) returns `split_part`, reconstructed
`joined_statement`, bounded `parts` with UTF-8 byte `offset`/`length`, and a
`group` object (`parent`, `child` or `standalone` with its children). Grouping
is read-time (no schema change): a grouped request loads filtered rows plus at
most 2000 batch rows per instance/database from the oldest matched time, so
large unfiltered historical queries are expensive and may miss older batches
beyond that bound; legacy split rows without `sequence_group_id` rely on the
conservative `statementRuns` fallback (see
[HTTP API § Grouped audit list](../../api/http.md#grouped-audit-list)).

## Open questions

- Owner: TBD (owner: repository maintainer).
- `FetchConfig` returns `AuditConfig.categories`
  (`control-plane/internal/ingest/ingest.go:FetchConfig`), but
  `Reporter::refresh_config` reads only `exclusions` and
  `config_refresh_seconds` (`agent/crates/agent-core/src/client.rs`); the
  agent's categories come from the local `CATEGORIES` setting. Whether the
  server should drive category selection is TBD (owner: product).

## See also

[Data](data.md) · [States](states.md) · [Flows](flows.md) ·
[gRPC audit API](../../api/grpc-audit.md) · [Containers](../../architecture/c4-containers.md) ·
[Configuration](../../operations/config.md) · [Errors](../../operations/errors.md) ·
[Threat model](../../security/threat-model.md)

Related feature documents still planned: `docs/features/inventory-tracking/`
and `docs/features/storage-and-retention/`.
