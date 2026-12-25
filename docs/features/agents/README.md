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
3. `GET /api/agents` computes the status on read with `health.Evaluate` (pure
   function; the online flag is the same 2-minute `last_seen_at` window as
   `online`). Nothing computed is stored.

## Data: `agent_audit_health`

Migration `0017_agent_audit_health.sql` (additive). Primary key
`(agent_id, path)`. Columns: `audit_name`, `enabled`, `status_desc`,
`newest_event_at`, `lag_seconds`, `disk_free_bytes`, `disk_total_bytes`,
`last_error_code`, `last_error_message` (all nullable except `audit_name`: NULL =
not measured), `reported_at` (UTC, when the control plane received it).

## Status rules (`internal/health`)

| Condition | Code | Status |
|---|---|---|
| Audit disabled (`enabled` false) | `audit_disabled` | critical |
| `status_desc` not `STARTED` (and audit not already reported disabled) | `audit_stopped` | critical |
| Last read error code or message present (e.g. 33224, missing files) | `read_error` | critical |
| Lag > 15 min, agent online | `lag` | warn |
| Lag > 60 min, agent online | `lag` | critical |
| Disk free < 2 GB | `disk_low` | warn |
| Disk free < 512 MB | `disk_low` | critical |
| Last heartbeat older than 5 min (not revoked, at least one heartbeat) | `agent_offline` ("Agente sin reportar desde hace N min", N whole minutes) | critical |
| No report ever | `no_data` ("sin datos de salud") | unknown |

Thresholds are strict (`>` / `<`) and fixed in code (configurable later). Lag is
ignored while the agent is offline (no heartbeat within 2 minutes, `health.OnlineWindow`, the UI
"en línea" flag). The 5-minute silence threshold is the constant `health.OfflineThreshold` (configurable
later); an agent that never sent a heartbeat stays `unknown`. The percentage free is added to the disk
message only when `disk_total_bytes` is known (SQL Server reports free space
only today). The agent status is the worst reason; reasons are listed worst
first, each with a stable `code`, a Spanish `message` and the audit `path`.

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
controld cap) no "Falta …" finding is raised and `followed_coverage` is empty: the absence of a specification proves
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

`followed_coverage` in the `health` object of `GET /api/agents` marks each followed table as covered when an enabled
platform database specification of that database has an OBJECT detail on its schema and table, or a SCHEMA detail on its
schema.

## API

`GET /api/agents` items gain `health` and `GET /api/overview` gains
`agents_health` (`{warn, critical}`, scoped like `agents_online`). See
`docs/api/http.md`.

## Notifications

`health.Monitor` (`internal/health/monitor.go`, started by `controld` next to the rules
engine) evaluates every non-revoked agent each 60 s and compares the result with the last one
stored in `agent_health_state` (migration `0018_agent_health_state.sql`: `agent_id`, `status`,
`changed_at`, `notified_at`). One message is sent per change to `warn` or `critical`, one when a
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
(Spanish) and, when `--public-url` is set, a link `<public-url>/?view=agents`.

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
before acting, so one id runs once. Operator view:
`docs/operations/remote-agent-actions.md`.
