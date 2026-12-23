---
title: Alarms — states
owner: TBD
sources:
  - control-plane/internal/store/alarms.go
  - control-plane/internal/rules/engine.go
  - control-plane/internal/api/alarms.go
  - control-plane/internal/store/migrations/0001_init.sql
verified: 1769dc3
status: current
---

# States

## Incident

An incident is one alarm occurrence for one rule and one group key
(`Incident`, `control-plane/internal/store/alarms.go:65`). The stored status
values are `open`, `acknowledged` and `resolved`
(`IncidentOpen`/`IncidentAcknowledged`/`IncidentResolved`,
`control-plane/internal/store/alarms.go:17-19`). The API exposes
`acknowledged` as `ack` (`incidentStatusAck`, `control-plane/internal/api/alarms.go`).

```mermaid
stateDiagram-v2
    [*] --> open: group count >= threshold, no active incident
    open --> open: still breaching, refresh count
    open --> acknowledged: POST /api/incidents/id/ack
    acknowledged --> acknowledged: still breaching, refresh count
    acknowledged --> acknowledged: POST ack again (no-op)
    open --> resolved: POST /api/incidents/id/resolve
    acknowledged --> resolved: POST /api/incidents/id/resolve
    open --> resolved: group not breaching for a full window
    acknowledged --> resolved: group not breaching for a full window
    resolved --> resolved: group still breaching (recorded, no new incident)
    resolved --> resolved: still breaching past 24 h (one escalation notification)
    resolved --> resolved: group no longer breaching (cleared_at recorded)
    resolved --> open: group cleared then breaches again (new incident)
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| none | `open` | engine tick sees a group with `COUNT(*) >= threshold` in the window | no incident with status `open` or `acknowledged` for `(rule_id, group_key)` | `OpenIncident` (`alarms.go:547`) called from `evaluateRule` (`control-plane/internal/rules/engine.go:74`) |
| `open` | `open` (refresh) | next tick, group still breaching | incident found in the active map by group key | `UpdateIncident` (`alarms.go:573`) from `engine.go:69` |
| `acknowledged` | `acknowledged` (refresh) | next tick, group still breaching | same | `UpdateIncident` from `engine.go:69` |
| `open` | `acknowledged` | `POST /api/incidents/id/ack` | stored status is `open` | `AckIncident` (`alarms.go:581`) via `handleIncidentSub` (`control-plane/internal/api/alarms.go`) |
| `acknowledged` | `acknowledged` | `POST /api/incidents/id/ack` | status is already `acknowledged`; the API skips the store update | `handleIncidentSub` (comment: "ack of an acknowledged incident is a no-op") |
| `open` | `resolved` | `POST /api/incidents/id/resolve` | status is not `resolved` (API pre-check) | `ResolveIncident` (`alarms.go:613`) via `handleIncidentSub` |
| `acknowledged` | `resolved` | `POST /api/incidents/id/resolve` | status is not `resolved` | `ResolveIncident` via `handleIncidentSub` |
| `open` | `resolved` | engine tick | group not breaching and `now - last_event_at >= window` | `ResolveIncident` from `evaluateRule` (`engine.go:95-99`) |
| `acknowledged` | `resolved` | engine tick | same | `ResolveIncident` from `evaluateRule` |
| `open` (`notified_at` NULL) | `open` (`notified_at` set) | notification delivered | a notifier exists for the channel and `Notify` returns nil | `MarkIncidentNotified` (`alarms.go:588`) from `engine.go:90` |
| `resolved` | `resolved` (continuation) | engine tick sees the same group still breaching | it is the latest incident of the group, `cleared_at` is NULL, and the group has an event before `closed_at + window` | `ContinueIncident` from `evaluateRule` |
| `resolved` | `resolved` (escalation) | same, and `now - closed_at > 24 h` (`ContinuingEscalation`) | `escalated_at` is NULL | notification (subject `sigue ocurriendo`) then `MarkIncidentEscalated` |
| `resolved` | `resolved` (cleared) | engine tick does not see the group, or its earliest event since the close is at/after `closed_at + window` | latest incident of the group, resolved, `cleared_at` NULL | `MarkIncidentCleared` from `evaluateRule` |
| `resolved` | `open` (new incident) | engine tick sees the group breaching again | latest incident is resolved and `cleared_at` is set | `OpenIncident` from `evaluateRule` |

Enum values in use:

- Stored `status`: `open`, `acknowledged`, `resolved`.
- API incident `status`: `open`, `ack`, `resolved`.
- `GET /api/incidents?status=`: `open`, `ack`, `resolved`, `all`; omitting
  `status` lists `open` and `acknowledged` only (`handleIncidents`,
  `control-plane/internal/api/alarms.go`).

`resolved` is not reopenable in place: no code path moves an incident out of
it. While its group keeps breaching continuously it is continued
(`ContinueIncident`, no new incident and no new notification) and can send one
`sigue ocurriendo` escalation after 24 h. Once the group clears, `cleared_at` is
recorded and a later breach opens a new incident (`OpenIncident`), because the
`OpenIncident` guard only looks at `open` and `acknowledged` (`alarms.go`).
`acknowledged` incidents stay active and are never reopened as new ones.

## Findings

- The `status` column has no `CHECK` constraint (`0001_init.sql:63-72`), unlike
  `alarm_rules.enabled` or `alarm_rules.threshold`. The enum exists only as Go
  constants; `incidentStatusName` returns any unknown value unchanged, so a
  manually written status would be exposed verbatim by the API.
- Acknowledging an already acknowledged incident is a silent `200` no-op,
  while acknowledging or resolving a resolved incident is a `409`
  (`incident already resolved`). The no-op is deliberate per the API comment
  but the asymmetry is easy to miss for clients.
- Incident resolution compares the engine clock (`now`) with
  `last_event_at`, which is `MAX(occurred_at)` from `audit_events`
  (`CountGroups`, `alarms.go:313`), i.e. the agent's event timestamp. Clock
  skew between an agent and `controld` delays or advances resolution.
- `notified_at` is persisted and used for the silence window but is not part
  of `incidentResponse` (`control-plane/internal/api/alarms.go`), so operators
  cannot see from the API whether an incident was notified.
