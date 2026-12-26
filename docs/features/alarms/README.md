---
title: Alarms
owner: TBD
sources:
  - control-plane/internal/rules/**
  - control-plane/internal/store/alarms.go
  - control-plane/internal/store/alarm_conditions.go
  - control-plane/internal/store/alarm_coverage.go
  - control-plane/internal/store/alarm_filter.go
  - control-plane/internal/api/alarms.go
  - control-plane/internal/store/migrations/0001_init.sql
  - control-plane/internal/store/migrations/0006_alarm_notifications.sql
  - control-plane/internal/store/migrations/0016_incident_activity.sql
  - control-plane/internal/store/migrations/0044_alarm_incident_spelling_index.sql
  - control-plane/internal/store/incident_notes.go
  - docs/images/alarm-incidents.svg
verified: db5df24
status: current
---

# Alarms

The alarms feature evaluates operator-defined rules over stored audit events,
turns threshold breaches into incidents per rule and group, and notifies the
configured channel. The engine is `control-plane/internal/rules/engine.go`,
persistence is `control-plane/internal/store/alarms.go`, and the HTTP surface
is `control-plane/internal/api/alarms.go` (routes registered at
`control-plane/internal/api/handler.go:206-209`).

![Alarm and incident lifecycle](../../images/alarm-incidents.svg)

Figure — Alarms: rule evaluation over stored events, the incident lifecycle and notification delivery.

## What it does

- A rule is a filter plus `group_by`, threshold, sliding window and
  notification action (`AlarmRule`, `control-plane/internal/store/alarms.go:49`).
- Every `--rules-interval` (default `30s`) the engine counts matching events per
  group in `[now-window, now)` and opens an incident when a group reaches the
  threshold (`(*Engine).Run`, `control-plane/internal/rules/engine.go:123`;
  `CountGroups`, `control-plane/internal/store/alarms.go:313`).
- An active incident is refreshed while its group keeps breaching and
  resolved after a quiet window; the full lifecycle is in [States](states.md)
  (`(*Engine).evaluateRule`, `engine.go:50`).
- Every incident covers the events it was evaluated over
  (`alarm_incident_events`, `CoverIncident`). Once resolved those events never
  count again for any rule: a new incident opens only when uncovered events
  reach the threshold on their own, and resolved incidents are never continued
  or escalated.
- Covered-event cleanup is persistent and clock-safe: the next cleanup position
  (`rules.coverage_prune_cursor`) and a monotonic evaluation watermark
  (`rules.coverage_watermark`) are stored in `settings` and loaded at startup,
  and each evaluation tick cleans at most 1000 covered rows in 100-row steps,
  saving the cursor after each moved batch. Cleanup uses the watermark as its
  effective now; when a backward clock step could expose already-pruned
  coverage, rule evaluation times, window bounds and incident/notification
  timestamps clamp to the watermark so pruned events cannot re-alert (small
  backward steps keep late-event evaluation; real-time scheduling is not
  clamped). See [Data](data.md#alarm_incident_events).
- On opening an incident the engine notifies the rule's `notify_channel`
  (`log`, `webhook`, `email` or `slack`) unless the rule's silence window
  suppresses it (`(*Engine).notify`, `engine.go:108`).
- An incident exposes its related events, a breakdown and a CSV export,
  computed on demand with the engine's own conditions
  (`control-plane/internal/store/incident_events.go`; endpoints in [HTTP API](../../api/http.md)).
  When the rule selects a sensitive action by name, the detail, related-events
  list, breakdown and signed evidence export include the matching
  `UNREADABLE_RECORD` events of the same rule form (same filters, conditions,
  group and range) as the engine counted them; rule preview still excludes
  them. Batch/RPC_COMPLETED rows are hidden from ordinary incident views; a `rows_over`
  (massread) incident lists the access events linked to its batches instead of
  the batch rows and its `event_count` follows that view. The incident detail in
  both consoles also downloads its signed evidence ZIP
  (`GET /api/evidence?incident_id=<id>`).
- An incident records who acknowledged and resolved it and when (the session
  display name, `token de administrador` for the admin token, `sistema` for the
  engine's auto-resolve) and carries team notes of up to 2000 characters added
  with `POST /api/incidents/{id}/notes` (admin only). The detail returns both as
  `activity` and `notes` (`control-plane/internal/store/incident_notes.go`,
  `control-plane/internal/api/incident_detail.go`).
- Operators can preview a rule against stored events before saving it
  (`PreviewAlarmRule`, `control-plane/internal/store/alarms.go:440`).
- In the web console the active entries of Recomendadas offer "editar", which
  opens the rule editor for that rule (`RecommendedAlerts.svelte` →
  `RuleForm.svelte`). The editor edits the special conditions `after_failures`,
  `outside_schedule`, `first_seen`, `rows_over` and `classified` like the other
  fields: preview includes the chosen conditions, and `PUT` sends the chosen
  values (`null` removes a cleared condition, omitted keeps the stored one);
  editing `newhost` sends its `first_seen` unchanged so the server keeps the
  learned pairs. The read-only condition text was removed. The native condition
  contract is in [alert catalog](../alert-catalog/README.md#rule-conditions).
- The `classified` recommended template groups under "Datos y estructura" and
  activates with no inputs: its `inputs` is empty (`[]`), its `group_by` is
  `["principal", "object_name", "instance_id"]` and activation posts an empty
  `{}` body to `/api/alarm-templates/classified/activate`. Its explanation and
  `coverage_gaps` (for example an instance not auditing `dml`) are shown by the
  recommended list, and the rule editor offers `object_name` in its group-by
  choices so editing a classified rule shows and keeps that grouping.
- Incidents of the `baseline` template carry `changes` in their detail (section,
  database, key, before/after and rollback hint). The web console shows them in
  a "Cambios detectados" block with a copy button for the T-SQL rollback or
  "sin rollback automático" when none is derived, and renders a baseline
  incident with no related events without an empty event table. Recommended
  alerts list the new `trustworthy`, `clr`, `ownership`, `serverrole` and
  `baseline` templates and show any `coverage_gaps.message` (for example
  "sin línea base").

Use cases:

- A security admin creates a rule such as "more than 5 failed logins per
  principal in 10 minutes" and receives an email or Slack message.
- An admin acknowledges an incident from the list and resolves it once the
  cause is gone; viewers can read the same list.
- An admin previews a filter and group-by over the last 24 hours to tune the
  threshold before enabling the rule.

Who uses it:

| Person | What they can do | Access |
|---|---|---|
| Security / compliance admin | create, change, enable/disable and delete rules; acknowledge and resolve incidents and add notes; configure SMTP | Admin role for every write |
| Viewer | read rules and incidents | `GET` only |

The policy comes from `accessReadOnly` (`control-plane/internal/api/auth.go:49`):
a viewer may only issue `GET` on the alarm routes, the admin role may do
everything. SMTP settings are admin-only (`accessAdmin`,
`handler.go:214-215`).

## Components (C4 level 3)

```mermaid
flowchart TB
    subgraph web["Web SPA (web/src/lib)"]
        av["AlarmsView.svelte"]
        rf["RuleForm.svelte"]
        af["alarmFilter.js"]
    end
    subgraph api["controld HTTP API (internal/api)"]
        ar["alarms.go: rule and preview handlers"]
        ai["alarms.go: incident handlers"]
        smtpapi["settings.go: SMTP handlers"]
    end
    subgraph eng["Rules engine (internal/rules)"]
        run["Engine.Run"]
        ev["Engine.Evaluate"]
        nt["Engine.notify"]
        nf["Notifiers: log, webhook, email, slack"]
    end
    subgraph st["Store (internal/store, SQLite)"]
        sr["alarms.go"]
        sf["alarm_filter.go"]
        ss["settings.go"]
        db[("alarm_rules, alarm_incidents, settings")]
    end
    smtp["SMTP server (external)"]
    hook["Webhook / Slack endpoint (external)"]
    logs["slog output"]

    av --> ar
    av --> ai
    rf --> af
    rf --> ar
    av --> smtpapi
    ar --> sr
    ai --> sr
    smtpapi --> ss
    sr --> db
    ss --> db
    run --> ev
    ev --> sr
    ev --> sf
    ev --> nt
    nt --> nf
    nf -->|"email"| smtp
    nf -->|"webhook, slack"| hook
    nf -->|"log"| logs
    smtpapi -.->|"live SMTP settings"| nf
```

The dotted edge is the shared `*rules.SMTPSettings` holder: the API writes it
(`control-plane/internal/api/settings.go:putSMTP`) and the email notifier reads
it on every send (`NewLiveEmailNotifier`, `control-plane/internal/rules/notify.go`).

| Component | Responsibility | Code |
|---|---|---|
| Rules engine | evaluator loop, per-rule counting, incident open/update/resolve, notification dispatch | `control-plane/internal/rules/engine.go` |
| Notifiers | deliver to log, webhook, email and Slack; SMTP client and failure categories | `control-plane/internal/rules/notify.go` |
| Alarm store | rule and incident persistence, group counting, preview | `control-plane/internal/store/alarms.go` |
| Incident notes | team notes per incident | `control-plane/internal/store/incident_notes.go` |
| Alarm filter | decode, validate and compile a filter to SQL conditions | `control-plane/internal/store/alarm_filter.go` |
| SMTP settings store | persist and load SMTP settings, password encrypted with the master key | `control-plane/internal/store/settings.go` |
| HTTP handlers | rule, preview, incident (detail, related events, breakdown) and SMTP endpoints | `control-plane/internal/api/alarms.go`, `control-plane/internal/api/incident_detail.go`, `control-plane/internal/api/settings.go` |
| Web UI | alarm list, rule editor, filter rows | `web/src/lib/AlarmsView.svelte`, `web/src/lib/RuleForm.svelte`, `web/src/lib/alarmFilter.js` |
| Web incident detail and recommended alerts | baseline changes block, rollback copy, template coverage gaps, editable active recommended rules and special conditions | `web/src/lib/IncidentDetail.svelte`, `web/src/lib/RecommendedAlerts.svelte`, `web/src/lib/ActivateTemplate.svelte`, `web/src/lib/RuleForm.svelte`, `web/src/lib/alarmTemplates.js`, `web/src/lib/ruleConditions.js`, `web/src/lib/alarmRuleForm.js` |

## Depends on / used by

- Uses: the SQLite store (`audit_events`, `alarm_rules`, `alarm_incidents`,
  `alarm_incident_events`, `incident_notes`, `settings`); the notifier set from `DefaultNotifiers`
  (`control-plane/internal/rules/notify.go`).
- Uses externally: an SMTP server for the `email` channel; an HTTP endpoint for
  `webhook` and `slack`. The SMTP server is listed as an external system in
  [C4 context](../../architecture/c4-context.md).
- Used by: the dashboard's incident counters and recent incidents
  (`control-plane/internal/store/dashboard.go:486`,
  `control-plane/internal/store/dashboard.go:517`), the web UI, and the HTTP
  API.
- Without SMTP configuration the API rejects an `email` rule with
  `email notifications require SMTP configuration (Settings > SMTP)`
  (`handleCreateAlarmRule`, `control-plane/internal/api/alarms.go`).

## Maintenance windows

The Alarms view includes a **Ventanas de mantenimiento** section in both the web
and desktop consoles (desktop **Mantenimiento** pane; viewer read-only, admin
create, edit and delete through `GET/POST/PUT/DELETE /api/maintenance-windows`).
Each window has an optional instance (empty means all instances), `starts_at` and
`ends_at` edited as local times in the platform time zone and sent as RFC3339 UTC,
and an optional note; the server requires `ends_at > starts_at` and the UI mirrors
that validation and shows server errors unchanged. The list marks each window as
active, upcoming or past on the half-open interval `[starts_at, ends_at)`.

While a window is active, the rules engine still opens, updates and covers
incidents, but does not send the opening notification and logs the suppression.
A window matches a rule when `instance_id` is null (all instances), when the
rule filter's `instance_id` equals the window instance, or when the rule groups by
`instance_id` with that value; an unscoped rule matches only a global window.
Agent audit-health notices are not affected, and `silence_minutes` behaviour is
unchanged before and after the window.

## See also

[Data](data.md) · [States](states.md) · [Flows](flows.md) · [HTTP API](../../api/http.md) ·
[Configuration](../../operations/config.md) · [Errors](../../operations/errors.md) ·
[Data classification](../../security/data-classification.md)

The audit-log side of the query (`audit_events` and its filters) is documented
in [the audit log feature](../audit-log/README.md); event retention in
`docs/features/storage-and-retention/`.
