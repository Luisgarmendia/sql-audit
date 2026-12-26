---
title: Agent audit health
owner: TBD
sources:
  - control-plane/internal/health/health.go
  - control-plane/internal/health/monitor.go
  - control-plane/internal/store/migrations/0018_agent_health_state.sql
  - control-plane/internal/store/agent_health.go
  - control-plane/internal/store/migrations/0017_agent_audit_health.sql
  - control-plane/internal/ingest/ingest.go
  - control-plane/internal/api/overview.go
  - control-plane/internal/api/integrity.go
  - control-plane/internal/integrity/integrity.go
  - control-plane/internal/store/migrations/0040_audit_resilience.sql
  - control-plane/internal/store/migrations/0043_audit_reading_mode.sql
  - control-plane/internal/store/migrations/0045_audit_health_notice.sql
  - control-plane/internal/health/drift.go
  - control-plane/internal/store/migrations/0039_baseline.sql
  - web/src/lib/IntegrityPanel.svelte
  - desktop/src/app/integrity_view.rs
  - desktop/src/app/health_view.rs
verified: db5df24
status: current
---

# Agent audit health

Detects when SQL Server stops auditing and tells the operator. Stage 2 of the
audit coverage work (`odd/tasks/audit-health-stage2.md`, S3/S4).

## Flow

1. Every heartbeat (30 s) the agent sends `HeartbeatRequest.audit_health`: one
   `AuditHealth` per audit path (see `docs/api/grpc-audit.md`). Older agents send
   nothing.
2. `ingest.Heartbeat` replaces the agent's rows in `agent_audit_health` in one
   transaction (`store.ReplaceAgentAuditHealth`): paths no longer reported are
   deleted, an empty report clears them. At most 64 paths per heartbeat are kept.
   Coverage fields (`audit_files`, `oldest_file_unix_ms`, `total_file_bytes`,
   `max_file_size_bytes`, `max_rollover_files`), `reading_mode`,
   `degraded_message` and `notice` are stored per path; `reading_mode` is
   `per_file`, `whole_pattern`, `full_scan_fallback` or `""` when unknown (old
   agents or unrecognized values); `degraded_message` and `notice` (informational
   reading notices, capped at 512 UTF-8 bytes on ingest) are kept separate from
   `last_error_*`, which carry only real read errors.
   The same heartbeat replaces the instance's `agent_file_counts` from
   `file_progress` (`store.ReplaceAgentFileCounts`, cap 200 distinct files; empty
   names and zero rows are skipped; an empty report clears the instance counts).
3. `GET /api/agents` computes the status on read with `health.Evaluate` (pure
   function; the online flag is the same 2-minute `last_seen_at` window as
   `online`). Nothing computed is stored.

## Data: `agent_audit_health`

Migration `0017_agent_audit_health.sql` (additive). Primary key
`(agent_id, path)`. Columns: `audit_name`, `enabled`, `status_desc`,
`newest_event_at`, `lag_seconds`, `disk_free_bytes`, `disk_total_bytes`,
`last_error_code`, `last_error_message` (all nullable except `audit_name`: NULL =
not measured), `reported_at` (UTC, when the control plane received it).
Migration `0040_audit_resilience.sql` adds the nullable coverage columns
`audit_files`, `oldest_file_unix_ms`, `total_file_bytes`, `max_file_size_bytes`,
`max_rollover_files`, `degraded_message`, plus `agent_file_counts(instance_id,
file_name, rows_delivered, updated_at)` (PK `instance_id, file_name`, cap 200 per
instance) and `integrity_seals` (see [Integrity seals](#integrity-seals)). Legacy
rows keep the new columns NULL. Migration `0043_audit_reading_mode.sql` adds the
non-null `reading_mode` column (`TEXT`, default `''`: `per_file`,
`whole_pattern`, `full_scan_fallback` or empty when unknown); existing rows
keep `''`. Migration `0045_audit_health_notice.sql` adds the non-null `notice`
column (`TEXT`, default `''`) for informational reading notices (unreadable-record
count, path-not-read and other non-error notices); ingest caps it at 512 UTF-8
bytes and existing rows keep `''`.

## Status rules (`internal/health`)

| Condition | Code | Status |
|---|---|---|
| Audit disabled (`enabled` false) | `audit_disabled` | critical |
| `status_desc` not `STARTED` (and audit not already reported disabled) | `audit_stopped` | critical |
| Last read error code or message present (e.g. 33224, missing files) | `read_error` | critical |
| `notice` non-empty (unreadable-record count, never-read path, other non-error notice) | `audit_notice` | warn |
| `degraded_message` non-empty (reduced exclusion rules; message = `degraded_message`) | `exclusions_degraded` | warn |
| `reading_mode` is `whole_pattern` or `full_scan_fallback` (single-cursor / failed incremental read message) | `reading_degraded` | warn |
| Coverage window and lag at least half the window apart (`atraso >= 50%` of window) | `coverage_at_risk` | warn |
| Lag reaches the full coverage window (`atraso >= window`) | `coverage_exceeded` | critical |
| Lag > 15 min, agent online | `lag` | warn |
| Lag > 60 min, agent online | `lag` | critical |
| Disk free < 2 GB | `disk_low` | warn |
| Disk free < 512 MB | `disk_low` | critical |
| Last heartbeat older than 5 min (not revoked, at least one heartbeat) | `agent_offline` ("Agente sin reportar desde hace N min", N whole minutes) | critical |
| No report ever | `no_data` ("sin datos de salud") | unknown |

Thresholds are strict (`>` / `<`) for the existing reasons and inclusive (`>=`)
for coverage, all fixed in code (configurable later). Lag is ignored while the
agent is offline (no heartbeat within 2 minutes, `health.OnlineWindow`, the UI
"en línea" flag). The 5-minute silence threshold is the constant
`health.OfflineThreshold` (configurable later); an agent that never sent a
heartbeat stays `unknown`. The percentage free is added to the disk message only
when `disk_total_bytes` is known (SQL Server reports free space only today). The
agent status is the worst reason; reasons are listed worst first, each with a
stable `code`, a `message` in the resolved language (`Accept-Language`, then
`SQLAUDIT_LANG`, default Spanish) and the audit `path`. A degraded message never
suppresses another reason and never turns into `read_error`; old agents that put
the text in `last_error_message` still show critical `read_error`.
A non-empty `notice` produces warn `audit_notice` with the localized message
`Aviso de lectura de auditoría: <notice>` / `Audit reading notice: <notice>`,
independent of `read_error`: a real read error can appear alongside it as
critical `read_error`. Older agents that put notice text in `last_error_message`
(no code) still show critical `read_error`.

`reading_degraded` warns while the path is read as `whole_pattern` or
`full_scan_fallback`, with the resolved-language message: for `whole_pattern`
`"The agent reads the audit path with a single cursor instead of file by file"`
(ES: `"El agente lee la ruta de auditoría con un solo cursor en lugar de archivo
por archivo"`); for `full_scan_fallback` `"The agent is re-reading all audit
files because the incremental read failed"` (ES: `"El agente está releyendo
todos los archivos de auditoría porque falló la lectura incremental"`).
`per_file` and empty (older agents) produce no reason. A `full_scan_fallback`
mode is reported for that poll and resets on the next clean poll, so the warning
clears when the next heartbeat reports a normal mode.

### Coverage risk

Coverage uses the last known audit health of the newest active path: the path
with the newest `newest_event_unix_ms` (ignoring a future timestamp, which falls
back to `lag_seconds`), or the smallest `lag_seconds` when no usable event time
exists. `elapsed = now - oldest_file_unix_ms` and
`atraso = now - newest_event_unix_ms` (falling back to `lag_seconds` when
the newest event time is missing or in the future). If `oldest_file_unix_ms` is
0/unusable (missing, non-positive, in the future) or no lag fact exists, no
coverage reason is produced.

The coverage window estimates how long the audit data is retained before SQL
Server deletes the oldest file. With retention facts
(`capacity = max_rollover_files * max_file_size_bytes`) and
`total_file_bytes > 0`, the average ingest rate is
`total_file_bytes / elapsed` and the estimated window is
`capacity * elapsed / total_file_bytes`; with a few small files this gives days
or weeks (no startup false alarm), and when files are full at capacity it
approaches `elapsed` as before. When capacity or `total_file_bytes` is missing
or 0, the window falls back to plain `elapsed`.

`coverage_at_risk` warns when `atraso >= window/2` (50 %) and
`coverage_exceeded` is critical when `atraso >= window` (the audit may already
be rolling over and losing events); `coverage_exceeded` replaces
`coverage_at_risk` for that path. The server message follows the resolved
language (`Accept-Language`, then `SQLAUDIT_LANG`, default Spanish) and includes
hours with one decimal, for example `Cobertura estimada de auditoría: ~10.0 h;
el agente está atrasado 6.0 h (...)` when based on the ingest rate, or
`Cobertura de auditoría: ~10.0 h; ...` when falling back to elapsed (English
`Estimated audit coverage: ...` / `Audit coverage: ...`); both reasons also
evaluate while the agent is offline using its last known values (a long offline
agent can show `agent_offline` together with a coverage warning/critical).

On Linux the folder listing may not expose a usable creation time; the agent
derives the oldest file time from the audit file name timestamp (a conservative
estimate; coverage appears slightly shorter, so warnings can fire early) and
reports 0 if no usable time exists, which produces no coverage reason. Windows
uses the file creation time.

## Configuration drift

Since the agent reports `HeartbeatRequest.audit_spec_state` (`odd/tasks/evasion-detection.md`, S3/S4), `ingest.Heartbeat`
stores the latest one per agent in `agent_spec_state` (migration `0021_agent_spec_state.sql`: `agent_id`,
`state` JSON, `reported_at`). It is bounded: 16 server specs, 128 groups per spec, 512 database specs, 256 details
per spec, names 256 bytes, class 32, error message 2048. Platform (`SqlAuditPlatform*`) specs are kept before any cap
is applied, and the stored state gets `truncated` when the agent reported it or any cap cut data. A heartbeat without it (older agent, or before the first
collection) keeps the previous one. `health.Evaluate` takes an optional `SpecInput` (nil: no drift reason) and compares
it with what the control plane can compute:

| Condition | Code | Status | Message |
|---|---|---|---|
| Group of the instance categories missing (`factory.ExpectedServerGroups`) | `audit_drift` | critical | "Falta el grupo X en la especificación del servidor" |
| `LOGIN_CHANGE_PASSWORD_GROUP` or `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP` missing and never reported by the instance (script not re-applied) | `audit_script_outdated` | unchanged (not notified) | "El script de auditoría está desactualizado: …" (password changes/unlocks, or table GRANT/REVOKE/DENY) |
| `SqlAuditPlatform_Server` missing / disabled | `audit_drift` | critical | "Falta la especificación SqlAuditPlatform_Server" / "La especificación SqlAuditPlatform_Server está deshabilitada" |
| No platform spec in master with EXECUTE on `sys.xp_cmdshell` | `audit_drift` | critical | "Falta la especificación de xp_cmdshell en master" |
| Any `SqlAuditPlatform*` database spec disabled | `audit_drift` | critical | "La especificación SqlAuditPlatform_DB está deshabilitada en <db>" |
| Group on the server spec that the categories do not generate | `audit_drift_extra` | warn | "Grupo adicional X en la especificación del servidor" |
| The agent could not read the catalog (`config_error_*`), or reported no specification at all while its audit exists (no visibility permission returns zero rows) | `drift_unknown` | warn | "Sin permiso para verificar la configuración" (nothing else is compared) |

While the state is `truncated` (agent database limit, master or a database unreadable for a non-permission reason, or a
controld cap) no "Falta …" finding is raised: the absence of a specification proves
nothing. Disabled and extra findings stay. An agent whose instance is not in the stored categories gets no drift
evaluation (it is not read as "all categories").
`SENSITIVITY_CLASSIFICATION_CHANGE_GROUP` (ddl) exists only on SQL Server 2019+: it is required only when the server
major version is known to be >= 15 and is never extra when present. The control plane does not store the server
version yet, so today it is never required. The per-database DML specification list is not persisted, so its absence
cannot be detected. Drift is re-evaluated on every read and every monitor check, and notified like the rest
of health, on a status change or a new kind of reason (see [Notifications](#notifications); the monitor
message lists the drift reasons).

`LOGIN_CHANGE_PASSWORD_GROUP` and `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP` are missing from every installation
scripted before they existed, so each is `audit_drift` only after the instance has reported it. `ingest.Heartbeat`
keeps that memory per group in the `settings` table, one entry per instance (`audit.group_memory.<instance id>`: the
instance creation time, host and port plus the seen groups), written only when it changes and deleted when the
categories stop including `permission`. A different creation time, host or port does not match the entry.
Instances cannot be deleted today; code that adds deletion must delete the entry. When a group is absent but
remembered, ingest appends a `controld:remembered` entry to the stored server specifications, which `health` reads.
A failed memory read or write is logged and never fails the heartbeat: after a failed read the report shows
`audit_script_outdated` instead of `audit_drift` until the next successful one (a critical status may be notified as
recovered meanwhile); after a failed write the next report with the group retries.

`followed_coverage` in the `health` object of `GET /api/agents` marks each
followed object (table or procedure; `table` carries the object name) of the
agent's instance as covered (`covered_by_spec: true`) when at least one stored
event of that instance, database and object (`schema.name`, case-insensitive)
at or after the follow `created_at` exists, the same rule as the API status
`covered`, and `false` while `pending`. It is derived from stored events and
platform data and no longer depends on an enabled platform database audit
specification; the field name is kept for compatibility, and it is reported for
every followed object of the instance even when the agent never sent
specification state (`health/drift.go`, `api/overview.go`, `docs/api/http.md`).

## API

`GET /api/agents` items gain `health` and `GET /api/overview` gains
`agents_health` (`{warn, critical}`, scoped like `agents_online`). The health
`audits[]` objects also expose the additive coverage fields,
`degraded_message`, `reading_mode` and `notice` (always present, `""` when none);
reason codes and server messages
(localized by `Accept-Language` / `SQLAUDIT_LANG`, default Spanish) include the
new codes above, including `reading_degraded` and `audit_notice`. Reconciliation, seals and
verification are under `/api/integrity/*`:
see `docs/api/http.md`.

## Web console

The agent health views (`web/src/lib/agentHealth.js`, `AgentsTable.svelte`,
`HealthCard.svelte`) know `audit_notice` (warn), `exclusions_degraded` (warn),
`reading_degraded` (warn), `coverage_at_risk`
(warn) and `coverage_exceeded` (critical). Each reason shows its localized
title (ES/EN) followed by the server message when present (the web console's
API client sends its active locale as `Accept-Language: es|en`, so the server
message follows the interface language),
which carries the hours for coverage and the rule count, cause and retry time
for degraded exclusions and the reading mode detail for `reading_degraded`;
without a message the descriptor title alone is shown. Every reason
remains listed in the agent details and the most severe one is used by the
dashboard card and badge, so a new reason never hides another.

The reading mode is visible in both consoles: the web Agents table adds a
localized **Modo de lectura** (`Reading mode`) column when any audit of the
agent reports a non-empty `reading_mode` (`Por archivo`/`Per file`,
`Patrón completo`/`Whole pattern`, `Respaldo de lectura completa`/`Full-scan
fallback`; `per_file` is ok, the degraded modes warn, unknown non-empty values
show as sent, an empty audit shows `—` when the column is present), and the
desktop health detail adds a
`modo de lectura: <label>` (`reading mode: <label>`) line per audit, omitting
empty values and showing unknown non-empty values as sent. Its
`reading_degraded` reason shows the server message, or the localized fallback
title when the message is empty.

Both consoles show a non-empty `notice` in the audit detail: the web Agents
table adds an `Aviso`/`Notice` row and the desktop adds `aviso: <notice>` /
`notice: <notice>`; an empty notice is hidden. The `audit_notice` reason uses
the localized title `aviso de lectura de auditoría` / `audit reading notice`
when the server message is empty.

In the web console, Integrity is a dedicated **Integridad** view
(`?view=integrity`, after Reports). It has an instance selector, the selected
instance's missing seal hours from the dashboard `attention` data, a seals
summary, a refresh button and the `i` (instance), `s` (seal), `v` (verify) and
`r` (refresh) shortcuts; the `Integridad` button on an Agents row and integrity
attention items open it with the instance preselected. `IntegrityPanel.svelte`
inside the view loads `GET /api/integrity/reconciliation?instance_id=` and
`GET /api/integrity/seals?instance_id=`:

- **Reconciliación:** summary (`archivos`, `entregadas`, `guardadas`, `ok`)
  and one row per file (`archivo`, `entregadas`, `guardadas`, `diferencia`,
  `estado` = `ok`/`falta`/`sobra`, where negative difference is delivered but
  not stored and positive is stored without a delivered count). A note explains
  the counts since agent start, the 200-file cap and buffered rows; an empty
  answer shows "Sin reconciliación aún."
- **Sellos:** period start/end labelled with the platform zone (or `UTC` when
  there is none), event count and short hash with the full hash on hover; empty
  answer shows "Sin sellos aún." `Exportar JSON` downloads
  `GET /api/integrity/seals?instance_id=&format=json` with the Bearer token
  and asks for a save location when available. `Verificar` calls
  `GET /api/integrity/verify` over the listed seal range (or the last 24 hours
  when there are no seals) and shows either the valid count or each mismatch
  period and reason (`event_count_mismatch`, `hash_mismatch`,
  `prev_hash_mismatch`). `Sellar ahora` (`POST /api/integrity/seal` with
  `{instance_id}`) is enabled for admins only, shows the created count and
  reloads the seal list; viewers see it disabled and keep the read-only export
  and verification actions.
- Failures of either read show an alert with a retry button; sealing, exporting
  and verification errors are reported next to their controls. The panel uses
  the existing tokens, wraps its controls and scrolls its tables on narrow
  widths.

## Reconciliation

`GET /api/integrity/reconciliation?instance_id=` compares the latest reported
`agent_file_counts` with stored events: per reported file, `delivered` is
`rows_delivered`, `stored` counts `audit_events` of the instance whose
`json_extract(raw, '$.file_name')` equals the file and whose `received_at` is at
or after the newest stored agent start (`agents.started_at`, from the heartbeat's
`started_unix_ms`), and `difference = stored - delivered`; `summary` aggregates
`files`, `delivered`, `stored` and `ok` (true when every difference is 0). When no
agent start is stored (old agent) the response `started_at` is null and all
stored events of each reported file count, a reference independent of server
restarts. Limits: only files the agent reports (at most 200 per instance,
zero-row files omitted) are compared; counts are in-memory on the agent since
its process start and reset on restart. Rows still buffered or not yet accepted
appear as delivered-only (negative difference) until sent; stored-only rows
(positive difference) can come from events recorded before the reported start,
an agent restart, duplicate/replayed rows or files left out by the 200 cap.

## Integrity seals

The control plane seals closed UTC hours of stored events per instance with a
SHA-256 chain (`internal/integrity`). Events of `[period_start, period_end)`
(by `received_at`, UTC) are ordered by `sequence_no`; the canonical event hash
is SHA-256 over the length-prefixed fields `id`, `sequence_no`, `received_at`,
`occurred_at`, `instance`, `database` (nullable), `category`, `action`,
`principal`, `success` and `raw`. The seal `hash` is
SHA-256(`prev_hash` 32 bytes || concatenated event hashes); `prev_hash` is the
previous seal's hash for the instance, or 32 zero bytes for the first seal.
Empty hours are skipped and the next seal chains from the last seal before the
gap; the current open hour is never sealed. Seals are append-only (missing hours
before the latest seal are not backfilled, since that would break the chain). A
background job in `controld` runs every ~15 minutes and seals missing completed
hours, bounded to 24 hours per instance per run; `POST /api/integrity/seal`
(admin) seals a closed range on demand and is idempotent. `GET /api/integrity/seals?instance_id=&from=&to=&format=json`
lists seals and exports them as JSON; `GET /api/integrity/verify?instance_id=&from=&to=`
recomputes sealed hours and reports `{valid, checked, mismatches}`, detecting
changed (`hash_mismatch`), removed or added (`event_count_mismatch`) events and
chain breaks (`prev_hash_mismatch`).

The desktop console adds an **Integridad** view (0.1.54) with an instance picker,
the seal list, missing seal hours and seals summary, reconciliation, **Verificar**,
**Sellar ahora** for administrators and **Exportar JSON** (`e`); integrity items
in the dashboard «Requiere atención» band open this view with the instance
preselected. Both consoles expose the same Integrity view capabilities; see
[Audit integrity](../../operations/audit-integrity.md).

**Operating procedure:** see [Audit integrity](../../operations/audit-integrity.md)
for sealing, verification, export, reconciliation and coverage/degraded readings.

**Off-site export:** periodically save the seal JSON outside the control-plane
host. If the database is rebuilt, rows are deleted or retention removes sealed
events, the chain can no longer be recomputed and verification will not match
the exported seals; exported seals are the evidence to compare against.

## Notifications

`health.Monitor` (`internal/health/monitor.go`, started by `controld` next to the rules
engine) evaluates every non-revoked agent each 60 s and compares the result with the last one
stored in `agent_health_state` (migration `0018_agent_health_state.sql`: `agent_id`, `status`,
`changed_at`, `notified_at`). The new coverage and degraded reasons use the same rules
(a status change to warn/critical or a new reason code not yet seen under the alarm is
notified). One message is sent per change to `warn` or `critical`, one when a
new kind of problem appears under the same status (marked "nuevo problema"), and one on recovery
to `ok`; nothing else is repeated, also across restarts.

A kind is a reason `code`: its message, numbers and audit path do not count, and
`audit_script_outdated` is left out. Kinds accumulate while the agent is not `ok`, also across
changes between `warn` and `critical`, so one that goes away and comes back is not announced
again. Recovery to `ok` clears them.

The `status` column holds the status and, when it is not `ok`, `|` and the accumulated codes,
sorted and separated by commas: `ok`, `critical|audit_disabled,disk_low`. A row without codes
(written by an earlier version) takes the current ones without sending anything while its status
is unchanged. `changed_at` is when the status last changed, not when a kind was added.

A first `ok` report is only a baseline and `unknown` never notifies. An agent that is offline
for 2 to 5 minutes is skipped and keeps its state, so lag being ignored never reads as a
recovery. Past 5 minutes without a heartbeat it is `critical` (`agent_offline`) and notified once on
the transition; when heartbeats resume it is evaluated normally (recovery is sent if `ok`). The notification channels come from
`GET/PUT /api/settings/health` (`{"channel_ids": [...]}`, several allowed; see
`docs/features/notification-channels/README.md`); each enabled channel gets the message, a
disabled one is skipped and recorded as `suppressed`, and with no channels the state is still
updated but nothing is sent. Every send is recorded in the delivery history (source `health`,
source id = agent id). A change or new kind is retried on the next check only when every channel failed. The
message carries the instance id, status, reasons
(in the server language: `SQLAUDIT_LANG`, default Spanish) and, when
`--public-url` is set, a link `<public-url>/?view=agents`.

## Baseline snapshot

At startup and every 6 hours the agent also sends a read-only baseline snapshot
(`ReportBaseline`) of server configuration, server permissions and role
members, logins, database options and per-database permissions, roles and
principals. The control plane keeps the latest snapshot (`baseline_items`,
migration `0039_baseline.sql`) and the differences against the previous complete
snapshot (`baseline_changes`, before null = added, after null = removed; the
first snapshot of an instance only seeds it). Incomplete or errored streams leave
the previous snapshot untouched. History keeps the latest 5,000 changes per
instance and at most 90 days. Sections, encodings, caps and failure handling are
in [audit ingestion](../audit-ingestion/README.md#baseline-snapshot) and the gRPC
docs; current items and changes are served by `GET /api/baseline` and
`GET /api/baseline/changes`, and the `baseline` alarm template evaluates the
covered changes and lists them (with rollback hints) in incident notifications
and `GET /api/incidents/{id}` `changes`.

## Remote actions

The console orders `restart` or `read_inventory`; the order travels in the heartbeat
reply to the agent identified by its certificate. Storage: `agent_orders` (who, when,
received, done, not possible or cancelled; migrations `0033_agent_orders.sql`,
`0034_agent_order_outcomes.sql`) and `agents.supported_actions`, `os`,
`started_at`. The agent records the order id in `remote-order.json` beside its buffer
before acting, so one id runs once. When restart is blocked, availability and
refusal bodies carry the additive `restart_blocker` (`not_a_service`,
`recovery_not_configured`, `recovery_unverified`); the web (`agentOrders.js`) and
desktop (`remote_view.rs`) consoles localize that structured code first and fall
back to the legacy English message of `restart_not_supported` for older servers
(the web console's POST refusal still uses the legacy message because its API
client exposes only the error text). `read_inventory` reads database names as
bounded `varbinary` with lenient UTF-16 decode (invalid code units become
U+FFFD) and isolates per-database parse and read failures: a database with an
invalid name becomes an error entry for that database only, the other databases
are still inventoried, and the order finishes `done` instead of staying
`received` (further orders are no longer refused with 409). Operator view:
`docs/operations/remote-agent-actions.md`.
