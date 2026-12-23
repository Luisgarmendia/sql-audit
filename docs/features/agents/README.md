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

## API

`GET /api/agents` items gain `health` and `GET /api/overview` gains
`agents_health` (`{warn, critical}`, scoped like `agents_online`). See
`docs/api/http.md`.

## Notifications

`health.Monitor` (`internal/health/monitor.go`, started by `controld` next to the rules
engine) evaluates every non-revoked agent each 60 s and compares the status with the last one
stored in `agent_health_state` (migration `0018_agent_health_state.sql`: `agent_id`, `status`,
`changed_at`, `notified_at`). One message is sent per change to `warn` or `critical` and one on
recovery to `ok`; nothing is repeated while the status is unchanged, also across restarts.
A first `ok` report is only a baseline and `unknown` never notifies. An agent that is offline
for 2 to 5 minutes is skipped and keeps its state, so lag being ignored never reads as a
recovery. Past 5 minutes without a heartbeat it is `critical` (`agent_offline`) and notified once on
the transition; when heartbeats resume it is evaluated normally (recovery is sent if `ok`). The notification channels come from
`GET/PUT /api/settings/health` (`{"channel_ids": [...]}`, several allowed; see
`docs/features/notification-channels/README.md`); each enabled channel gets the message, a
disabled one is skipped and recorded as `suppressed`, and with no channels the state is still
updated but nothing is sent. Every send is recorded in the delivery history (source `health`,
source id = agent id). The change is retried on the next check only when every channel failed. The
message carries the instance id, status, reasons
(Spanish) and, when `--public-url` is set, a link `<public-url>/?view=agents`.
