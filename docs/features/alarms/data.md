---
title: Alarms — data model
owner: TBD
sources:
  - control-plane/internal/store/alarms.go
  - control-plane/internal/store/alarm_filter.go
  - control-plane/internal/store/settings.go
  - control-plane/internal/store/migrations/0001_init.sql
  - control-plane/internal/store/migrations/0006_alarm_notifications.sql
  - control-plane/internal/store/migrations/0016_incident_activity.sql
  - control-plane/internal/store/migrations/0044_alarm_incident_spelling_index.sql
  - control-plane/internal/store/incident_notes.go
verified: 1769dc3
status: current
---

# Data model

The feature owns four tables, `alarm_rules`, `alarm_incidents`,
`alarm_incident_events` and `incident_notes`
(`control-plane/internal/store/migrations/0001_init.sql:50-74`,
`0016_incident_activity.sql`, `0030_alarm_incident_events.sql`), plus a
notification-silence column set added later
(`control-plane/internal/store/migrations/0006_alarm_notifications.sql`). SMTP
settings live in the generic `settings` key/value table
(`control-plane/internal/store/settings.go:12-21`).

```mermaid
erDiagram
    alarm_rules ||--o{ alarm_incidents : "rule_id"
    alarm_rules ||--o{ rule_channels : "rule_id (cascade)"
    alarm_incidents ||--o{ incident_notes : "incident_id"
    alarm_incidents ||--o{ alarm_incident_events : "incident_id"
    alarm_rules {
        TEXT id PK
        TEXT name
        TEXT filter
        TEXT group_by
        INTEGER threshold
        INTEGER window_seconds
        INTEGER silence_minutes
        TEXT notify_channel
        TEXT notify_target
        INTEGER enabled
        TEXT created_at
    }
    alarm_incidents {
        TEXT id PK
        TEXT rule_id FK
        TEXT group_key
        TEXT status
        INTEGER event_count
        TEXT opened_at
        TEXT last_event_at
        TEXT closed_at
        TEXT notified_at
        TEXT acknowledged_by
        TEXT acknowledged_at
        TEXT resolved_by
        TEXT resolved_at
        TEXT cleared_at
        TEXT escalated_at
    }
    incident_notes {
        TEXT id PK
        TEXT incident_id FK
        TEXT author
        TEXT text
        TEXT created_at
    }
    alarm_incident_events {
        TEXT incident_id PK
        TEXT event_id PK
    }
```

The foreign keys are enforced (`_pragma=foreign_keys(1)`,
`control-plane/internal/store/store.go:60`). `alarm_incidents.rule_id` has no
`ON DELETE CASCADE`: `DeleteRule` removes the notes and the incidents itself
in a transaction (`control-plane/internal/store/alarms.go:284`).
`incident_notes.incident_id` is `ON DELETE CASCADE`.

## Data dictionary

Timestamps are text in `timeLayout` = `2006-01-02T15:04:05.000000000Z`
(`control-plane/internal/store/store.go:16`). The API renders them as RFC 3339
Nano (`formatTime`, `control-plane/internal/api/handler.go:469`).

### `alarm_rules`

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `alarm_rules.id` | TEXT PRIMARY KEY | rule identifier | 32 lowercase hex chars from `crypto/rand` (`newID`) | `CreateRule` (`alarms.go:152`) |
| `alarm_rules.name` | TEXT NOT NULL | display name, also used in notifications | non-blank after trim (`validateRule`) | `CreateRule`, `UpdateRule` |
| `alarm_rules.filter` | TEXT NOT NULL | JSON-encoded `AlarmFilter` | see [Alarm filter](#alarm-filter) | `CreateRule`, `UpdateRule` |
| `alarm_rules.group_by` | TEXT NOT NULL | JSON array of event columns that form a group | at least one of `principal`, `instance_id`, `database_name`, `client_host`, `action` (`groupColumns`, `alarms.go`) | `CreateRule`, `UpdateRule` |
| `alarm_rules.threshold` | INTEGER NOT NULL, `CHECK (threshold > 0)` | matching events in one group needed to breach | > 0 | `CreateRule`, `UpdateRule` |
| `alarm_rules.window_seconds` | INTEGER NOT NULL, `CHECK (window_seconds > 0)` | sliding window length | > 0 and at most 604800 (7 days), enforced by `validateRule` | `CreateRule`, `UpdateRule` |
| `alarm_rules.silence_minutes` | INTEGER NOT NULL DEFAULT 0 | per rule/group notification silence | >= 0 | `CreateRule`, `SetRuleSilenceMinutes`, `UpdateRule` |
| `alarm_rules.notify_channel` | TEXT NOT NULL | legacy delivery channel, no longer read for delivery (kept one version) | `log`, `webhook`, `email`, `slack`; API writes store `log`, or the legacy value when sent (`planRuleNotify`, `control-plane/internal/api/alarms.go`; no DB check) | `CreateRule`, `UpdateRule` |
| `alarm_rules.notify_target` | TEXT NOT NULL | legacy target, no longer read for delivery. Migrated rules keep their old value (a plaintext URL until edited); API writes keep only an email list and store `""` for URLs, which live sealed in the channel; the API never returns it for webhook-type channels | email: comma-separated addresses; others: unused or a legacy URL | `CreateRule`, `UpdateRule` |
| `rule_channels.rule_id`, `rule_channels.channel_id` | TEXT NOT NULL, composite primary key; `rule_id` references `alarm_rules` `ON DELETE CASCADE`, `channel_id` references `notification_channels` with no cascade | notification channels of the rule (several allowed); a rule with none only logs. See [Notification channels](../notification-channels/README.md#routing) | existing ids | `SetRuleChannels`, `MigrateNotificationTargets` |
| `alarm_rules.enabled` | INTEGER NOT NULL DEFAULT 1, `CHECK (enabled IN (0, 1))` | rule is evaluated when 1 | `0`, `1` | `CreateRule` (API always sets 1), `SetRuleEnabled`, `UpdateRule` |
| `alarm_rules.created_at` | TEXT NOT NULL | creation time | `timeLayout` | `CreateRule` (kept by `UpdateRule`) |

`UpdateRule` (`control-plane/internal/store/alarms.go:182`) validates with
`validateRule` like `CreateRule`, replaces every editable column and keeps
`id` and `created_at`; a rejected update leaves the stored rule unchanged.

### `alarm_incidents`

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `alarm_incidents.id` | TEXT PRIMARY KEY | incident identifier | 32 lowercase hex chars (`newID`) | `OpenIncident` (`alarms.go:547`) |
| `alarm_incidents.rule_id` | TEXT NOT NULL REFERENCES `alarm_rules(id)` | owning rule | an existing rule id | `OpenIncident` |
| `alarm_incidents.group_key` | TEXT NOT NULL | group identity as a JSON object of `group_by` field to value, in field order | e.g. `{"principal":"sa"}` (`GroupKey`, `alarms.go`) | `OpenIncident` |
| `alarm_incidents.status` | TEXT NOT NULL | lifecycle state | `open`, `acknowledged`, `resolved` (`IncidentOpen`/`IncidentAcknowledged`/`IncidentResolved`, `alarms.go:17-19`; no DB check) | `OpenIncident` (`open`), `AckIncident`, `ResolveIncident` |
| `alarm_incidents.event_count` | INTEGER NOT NULL | uncovered matching events of the group | >= threshold when opened, then the latest count while active; for `rows_over` (massread) rules it follows the related-events view (linked access events, never batch rows); resolved incidents keep their evaluated count | `OpenIncident`, `UpdateIncident` (`ContinueIncident` is a legacy method the engine no longer calls) |
| `alarm_incidents.opened_at` | TEXT NOT NULL | when opened | `timeLayout` | `OpenIncident` |
| `alarm_incidents.last_event_at` | TEXT NOT NULL | `MAX(occurred_at)` of the uncovered group at the latest breach | `timeLayout` | `OpenIncident`, `UpdateIncident` (`ContinueIncident` legacy) |
| `alarm_incidents.closed_at` | TEXT | when resolved | `NULL` until resolved | `ResolveIncident`, `ResolveIncidentBy` |
| `alarm_incidents.notified_at` | TEXT | last successful notification | `NULL` until a notification succeeds | `MarkIncidentNotified` |
| `alarm_incidents.acknowledged_by` | TEXT | who acknowledged | `NULL` until acknowledged and for incidents that predate migration 0016; otherwise the session display name or `token de administrador` | `AckIncidentBy` |
| `alarm_incidents.acknowledged_at` | TEXT | when acknowledged | `NULL` as above; `timeLayout` | `AckIncidentBy` |
| `alarm_incidents.resolved_by` | TEXT | who resolved | `NULL` until resolved and for incidents resolved before migration 0016; otherwise the session display name, `token de administrador` or `sistema` (engine auto-resolve) | `ResolveIncidentBy` |
| `alarm_incidents.resolved_at` | TEXT | when resolved | `NULL` as above; equals `closed_at` when set | `ResolveIncidentBy` |
| `alarm_incidents.cleared_at` | TEXT | first evaluation after resolution that finds no uncovered matching event of the group; it no longer gates opening a new incident | `NULL` while uncovered events remain and for incidents that predate migration 0025; `timeLayout`; never overwritten | `MarkIncidentCleared` |
| `alarm_incidents.escalated_at` | TEXT | legacy: when the one "sigue ocurriendo" notification was sent before this change; the engine no longer sends escalation notifications | `NULL` until sent, for incidents that predate migration 0025 and for new incidents; `timeLayout`; never overwritten | `MarkIncidentEscalated` (legacy) |

### `alarm_incident_events`

One row per event an incident of the rule covers; every alarm rule records
these rows for the events an incident was evaluated over (`CoverIncident`).
Once an incident is resolved its covered events never count again toward
`threshold`, `event_count`, notification, breakdown or the related events of a
later incident. Rows are deleted with the rule (`DeleteRule`) and cleaned once
the event is gone or older than 7 days (or the legacy rule's wider stored
window) and no other incident of the group spans it (`PruneCoveredEvents`).
Each evaluation tick drains at most 1000 covered rows (`pruneBudget`) in ten
100-row steps (`pruneStep`); the next cleanup position
(`rules.coverage_prune_cursor` in `settings`) is saved after each step that
moved it and restored when the engine starts, so a restart resumes where it
stopped. The engine also persists a monotonic coverage watermark
(`rules.coverage_watermark`, the latest evaluation time ever seen) and always
uses it as the effective now for cleanup. A rule keeps the requested
`now` unless moving the clock back from the watermark could expose already
pruned coverage (`watermark - now > MaxRuleWindowSeconds - window`); in that
case its evaluation time, window bounds and incident/notification timestamps
clamp to the watermark, so pruned events cannot re-alert. Small backward steps
keep late-event evaluation and real-time scheduling is not clamped. A
far-future clock raises the watermark permanently until wall time catches up
(conservative). Resolved incidents that predate this change have no rows here;
there is no backfill.

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `alarm_incident_events.incident_id` | TEXT NOT NULL | incident that covers the event | an existing incident id | `CoverIncident` |
| `alarm_incident_events.event_id` | TEXT NOT NULL | covered audit event id | an existing event id; a missing event is removed by pruning | `CoverIncident` |

### `incident_notes`

| Field | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|
| `incident_notes.id` | TEXT PRIMARY KEY | note identifier | 32 lowercase hex chars (`newID`) | `AddIncidentNote` (`incident_notes.go`) |
| `incident_notes.incident_id` | TEXT NOT NULL REFERENCES `alarm_incidents(id)` ON DELETE CASCADE | owning incident | an existing incident id | `AddIncidentNote` |
| `incident_notes.author` | TEXT NOT NULL | who wrote it | session display name or `token de administrador` | `AddIncidentNote` |
| `incident_notes.text` | TEXT NOT NULL | note body | 1 to 2000 characters after trim (checked by the API, `handleAddIncidentNote`) | `AddIncidentNote` |
| `incident_notes.created_at` | TEXT NOT NULL | when added | `timeLayout` | `AddIncidentNote` |

Migration `0016_incident_activity.sql` is additive: existing incidents keep the
new `alarm_incidents` columns `NULL`. Notes are listed oldest first using
`idx_incident_notes_incident_id (incident_id, created_at)`.

Migration `0025_incident_continuation.sql` is additive too: it adds
`cleared_at` and `escalated_at`, both `NULL` for existing incidents.
`0030_alarm_incident_events.sql` adds the coverage table and
`0032_alarm_incident_events_by_event.sql` indexes its `event_id`; both are
additive and existing resolved incidents start without covered rows.

`alarm_incidents` has `idx_alarm_incidents_rule_id` (`0001_init.sql:74`) and,
from additive migration `0044_alarm_incident_spelling_index.sql`, the
expression index `idx_alarm_incidents_rule_lower_group` on
`(rule_id, lower(group_key), opened_at, id)`, which serves the case-folded
past-incident lookup used by `keepIncidentSpelling`. There is no unique index
for an active incident; uniqueness of one active incident per
`(rule_id, group_key)` is enforced by the `INSERT ... WHERE NOT EXISTS` in
`OpenIncident` (`alarms.go:554-559`) plus the engine's in-memory check
(`control-plane/internal/rules/engine.go:evaluateRule`).

## Alarm filter

`AlarmFilter` (`control-plane/internal/store/alarm_filter.go`) is stored as
JSON in `alarm_rules.filter` and decoded by `(*AlarmFilter).UnmarshalJSON`.
Every key is optional; an empty filter matches everything.

| JSON key | Shape | Matches column | Valid values | Who writes it |
|---|---|---|---|---|
| `category` | plain string or text match | `category` | plain form must be one of `login`, `ddl`, `dml`, `permission`, `admin` (`dashboardCategories`, `control-plane/internal/store/dashboard.go:32`); operator form is not checked | API rule/preview body |
| `action` | plain string or text match | `action` | any string | API rule/preview body |
| `success` | boolean | `success` (`0`/`1`) | `true`, `false` | API rule/preview body |
| `instance` | plain string or text match | `instance_id` | any string | API rule/preview body |
| `database` | plain string or text match | `database_name` | any string | API rule/preview body |
| `object` | text match | `object_name` | string, operator object or array | API rule/preview body |
| `application` | text match | `application_name` | string, operator object or array | API rule/preview body |
| `principal` | text match | `principal` | string, operator object or array | API rule/preview body |
| `client_host` | text match | `client_host` | string, operator object or array | API rule/preview body |
| `statement` | text match | `statement` | string, operator object or array | API rule/preview body |

A text match is one of (`AlarmTextMatch`, `alarm_filter.go`):

- a plain string, matched case-insensitively (the column is folded with
  `unicodeFoldExpr`, `control-plane/internal/store/query.go:39`);
- one operator object;
- an array of 1 to 8 operator objects, combined with AND
  (`maxAlarmConditions = 8`).

The four legacy plain fields (`category`, `action`, `instance`, `database`)
keep exact, case-sensitive equality (`addExact` in `alarmFilterConditions`,
`alarm_filter.go:515`); their operator form is folded. Setting both forms of
one key is rejected with `filter key "<key>": set once`.

| Operator | Meaning | Notes |
|---|---|---|
| `eq` | equals | case-insensitive |
| `contains` | substring | `LIKE`, wildcards escaped (`escapeLike`, `query.go:102`) |
| `prefix` | starts with | `LIKE` |
| `suffix` | ends with | `LIKE` |
| `in` | one of a list | 1 to 20 non-empty values (`maxAlarmInValues = 20`) |
| `ne` | not equal | field must be present (non-empty after trim) |
| `not_contains` | does not contain | field must be present |
| `not_prefix` | does not start with | field must be present |
| `not_suffix` | does not end with | field must be present |
| `not_in` | none of a list | field must be present; 1 to 20 values |

Exactly one operator per object is required, an operator may not repeat for the
same key, and an unknown operator or key is rejected
(`validateAlarmTextMatch`, `validateAlarmFilter`). Positive operators treat an
absent field as empty text; negated operators never match an absent field.

## SMTP settings

Stored as rows in `settings` (`control-plane/internal/store/settings.go`).
The password is sealed with the master key (AES-256-GCM, AAD
`sqlaudit-smtp-password-v1`) and never returned by the API; see
[Data classification](../../security/data-classification.md).

| Field (`SMTPConfig`) | Settings key | Type | Meaning | Valid values | Who writes it |
|---|---|---|---|---|---|
| `Host` | `smtp.host` | string | SMTP server | non-blank; empty means SMTP is cleared | `SaveSMTP`, `SeedSMTP`, `ClearSMTP`; runtime `SMTPSettings.Set` |
| `Port` | `smtp.port` | int | SMTP port | 1-65535; defaults to 587 when 0 | same |
| `User` | `smtp.user` | string | SMTP username | any | same |
| `Password` | `smtp.password_enc` | base64 ciphertext | SMTP password | sealed with the master key | same |
| `From` | `smtp.from` | string | envelope sender | defaults to `User` when empty | same |
| `TLS` | `smtp.tls` | string | TLS mode | `starttls` (default), `tls`, `none` | same |
| (marker) | `smtp_seeded` | `1` | settings were seeded or managed, so flags/env never seed again | `1` | `markSMTPSeeded` |

At startup `loadSMTPSettings` seeds from flags/env only when the marker is
absent and no SMTP rows exist, then loads the stored values into the live
`*rules.SMTPSettings`
(`control-plane/cmd/controld/main.go:384`). Flags and environment variables
are listed in [Configuration](../../operations/config.md).

## Retention

Neither alarm table is pruned by the audit-event retention job, which only
deletes `audit_events` (`control-plane/internal/store/storage.go:151`).
Incidents live until their rule is deleted (`DeleteRule`), including resolved
ones; SMTP settings live until they are cleared through the API (an empty host)
or replaced. Backups snapshot the whole database (`SnapshotTo` uses `VACUUM INTO`,
`control-plane/internal/store/storage.go:172`), so both tables are included.
`TBD (owner: operations)` for a documented retention policy beyond that.

## Open questions

- `TBD (owner: operations)` Is there an intended retention period for
  resolved incidents, or is deleting the rule the only cleanup?
