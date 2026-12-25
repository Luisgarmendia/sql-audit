---
title: Notification channels
owner: TBD
sources:
  - control-plane/internal/store/notification_channels.go
  - control-plane/internal/store/migrations/0019_notification_channels.sql
  - control-plane/internal/store/migrations/0020_notification_deliveries.sql
  - control-plane/internal/store/notification_routing.go
  - control-plane/internal/store/notification_deliveries.go
  - control-plane/internal/api/notification_deliveries.go
  - control-plane/internal/rules/router.go
  - control-plane/cmd/controld/notify_migration.go
  - control-plane/internal/api/notification_channels.go
  - control-plane/internal/rules/deliver.go
  - control-plane/internal/rules/teams.go
  - control-plane/internal/rules/notify.go
  - control-plane/internal/store/migrations/0042_evidence_reports_maintenance.sql
  - web/src/lib/ChannelsSettings.svelte
  - web/src/lib/DeliveriesSettings.svelte
  - desktop/src/app/channels_view.rs
  - desktop/src/app/channels_model.rs
verified: db5df24
status: current
---

# Notification channels

Named, reusable places where SQL Audit notifies: `email`, `webhook`, `slack`
and `teams`. This page covers the channel store, the admin API, the delivery
path, the routing of alarm rules and audit health notifications through
channels, the delivery history and the migration of the old free-text targets
(stages C1 and C2 of `odd/tasks/notification-channels.md`). The web and desktop
Settings screens manage channels, the delivery history and the audit-health
channel selection.

## Storage

Table `notification_channels` (migration `0019_notification_channels.sql`):
`id`, unique `name`, `type`, `config` (non-sensitive JSON: the email
`recipients` and the `url_host` of the URL), `url_enc`, `enabled`, timestamps.
`url_enc` holds the webhook, Slack or Teams URL, including its token, sealed
with AES-256-GCM under the master key like the SMTP password. The AAD is
`sqlaudit-notify-channel-url-v1:` followed by the channel id, so a ciphertext
copied to another row does not open. Email channels use the global SMTP server
(Settings > SMTP) and have no URL. Reads return only `url_host` and `url_set`;
`Store.OpenNotificationChannel` decrypts for delivery.

## Delivery

`rules.Deliverer.Deliver(ctx, channel, notification)` is the one send path. It
returns a `Result{Status, Category, Message, Attempts}` (safe to show and to
store: no URL, token or SMTP server text) plus an error for logs.

| Type | What is sent |
|---|---|
| `webhook` | the JSON payload of alarm webhooks (`rule`, `group_key`, `event_count`, `opened_at`, `incident_id`, `incident_url`, `subject`, `lines`) |
| `slack` | `{"text": ...}` |
| `teams` | an Adaptive Card message (below) |
| `email` | plain text through the global SMTP settings |

Times in message texts use the platform time zone (`/api/settings/timezone`,
default `America/Tegucigalpa`) and name it, as in
`2026-03-01 06:00:00 America/Tegucigalpa (UTC-06:00)`. The `Router` reads the
setting once per notification; the webhook `opened_at` stays UTC.

### Teams payload

A Teams incoming webhook URL (the Workflows "Post to a channel when a webhook
request is received" URL, or a legacy Incoming Webhook connector) accepts:

```json
{"type": "message", "attachments": [{
  "contentType": "application/vnd.microsoft.card.adaptive",
  "content": {"$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
    "type": "AdaptiveCard", "version": "1.4",
    "body": [{"type": "TextBlock", "text": "[SQL Audit] ...", "weight": "Bolder", "wrap": true},
             {"type": "FactSet", "facts": [{"title": "Rule", "value": "..."}]}],
    "actions": [{"type": "Action.OpenUrl", "title": "Open in SQL Audit", "url": "..."}]}}]}
```

Incident cards list Rule, Status, Group, Events and Time; custom notifications
(audit health) turn `Key: value` lines into facts. The `actions` link appears
only when a public console URL is configured. Legacy Office 365 MessageCards
are not used because Microsoft is retiring that format. Success is HTTP 200 or
202.

### Retries

Up to 3 attempts with 300 ms then 1 s backoff, only for transient errors:
network errors and timeouts, HTTP 5xx and 429 (Slack and Teams), and
temporary SMTP replies (4xx) or connection failures (email). Permanent errors
(other 4xx, SMTP 5xx, authentication, TLS and configuration errors) fail on the
first attempt. The total time is bounded: 5 s for webhook, Slack and Teams, 25 s
for email (each SMTP attempt is capped at 10 s), or the caller's context
deadline when it is shorter. Webhooks keep their original policy (5xx and
network errors retry; 429 does not). A failing `QUIT` after the server accepted
the message is ignored so a retry never sends the message twice.

Result categories: `ok`, `configuration`, `network`, `timeout`, `http_4xx`,
`http_5xx`, `rate_limited`, `smtp_connection`, `smtp_tls`, `smtp_auth`,
`smtp_temporary`, `smtp_rejected`, `error`.

## API

See "Notification channels" and "Notification deliveries" in `docs/api/http.md`.

## Console UI

The web console (Settings) and the desktop console (Ajustes) manage the same
channels and delivery history: create, edit, enable/disable, test and delete
channels (a channel used by a rule or by audit health cannot be deleted), a
filterable delivery history with status, channel, source, category, message and
attempts, and the audit-health channel selection. URL channels are write-only:
only the host is shown.

## Routing

Alarm rules and audit health notifications deliver through channels; the legacy
free-text target is no longer read for delivery.

- `rule_channels(rule_id, channel_id)` (migration `0020_notification_deliveries.sql`)
  links a rule to any number of channels. Deleting a rule removes its links
  (`ON DELETE CASCADE`); a channel that a rule uses cannot be deleted (S3).
  A rule with no channels only logs and counts as notified.
- The health monitor sends to the channels in the setting `health.channel_ids`
  (JSON array of channel ids, set with `PUT /api/settings/health`).
- `rules.Router` is the single place that sends and records
  (`Router.Send` for alarms and health, `Router.Test` for the test endpoint).
  For each channel it delivers through `Deliverer.Deliver` and writes one
  `notification_deliveries` row. A disabled channel is skipped and recorded as
  `suppressed`; a channel that no longer exists or cannot be opened is recorded
  as `failed` (category `configuration`). The test endpoint sends even through a
  disabled channel.
- An incident counts as notified when at least one channel accepted the message.
  The health monitor treats a change as announced unless every channel failed
  (then it keeps the previous state and retries on the next check); suppressed
  channels do not cause a retry.
- Channels of one notification are served one after another, each within its own
  budget (5 s for webhook, Slack and Teams; up to 25 s for email). A rule with
  several slow channels therefore delays the alarm evaluation by the sum of their
  budgets; the engine does not deliver asynchronously.
- SMTP is never retried once the DATA command was accepted: a failure while
  writing or finishing the message body is not transient, because the server may
  already have delivered it.

## Delivery history

Table `notification_deliveries`: `id`, `channel_id` (NULL when the channel was
deleted; `ON DELETE SET NULL`), `source` (`alarm`, `health`, `test` or
`report`), `source_id` (incident id, agent id, channel id or report schedule
id), `status` (`sent`, `failed` or `suppressed`), `category`, `message`,
`attempts`, `created_at`. Migration `0042_evidence_reports_maintenance.sql`
rebuilt the table to allow the `report` source while preserving existing rows. `category`,
`message` and `attempts` come from `Result`: the message is the safe,
bounded result text (at most 500 characters stored), never `err.Error()`, so a
URL, token or SMTP server reply cannot reach the table. Rows are listed by
`GET /api/notification-deliveries` and purged after 30 days
(`store.DeliveryRetentionDays`) by the retention job in
`cmd/controld/retention.go`, which runs even when `retention_days` is 0.

## Migration of legacy targets

At startup, before serving, `controld` runs `Store.MigrateNotificationTargets`
once (the marker is the setting `notify.channels_migrated`; it needs the master
key to seal URLs, so it is Go code and not SQL):

- every distinct `(type, target)` of the alarm rules (`email`, `webhook`,
  `slack`; `log` and empty targets are skipped) becomes one channel and the rules
  are linked to it. Names are readable and unique: `Slack – hooks.slack.com`,
  `Email – dba@example.com (+1)`, with ` (2)`, ` (3)` appended when the name is
  taken. Email lists are compared as sets of addresses; URLs must match exactly.
- the health setting (`health.notify_channel` / `health.notify_target`) becomes
  `health.channel_ids` through the same dedupe, so a health target equal to a
  rule's target shares its channel. An existing `health.channel_ids` is kept.
- a target that is invalid (for example a URL without a host) is skipped and
  logged with the rule id; it never blocks startup.
- the legacy columns and settings are never read for delivery. v0.1.33 left
  them untouched; the cleanup below removes the plaintext URLs.

### Cleanup of legacy plaintext targets

Once `notify.channels_migrated` is set, `controld` runs
`Store.ClearLegacyNotificationTargets` once at startup (marker setting
`notify.legacy_targets_cleared`, written last, so an interrupted run repeats):

- `alarm_rules.notify_target` is cleared for `webhook`, `slack` and `teams`
  rules whose URL equals the URL (opened from its sealed form) of a channel of
  the same type linked to that rule.
- the `health.notify_target` setting is deleted when `health.channel_ids` is set
  and one of those channels has the same type and URL.
- email targets stay: they are shown and are not secrets.
- a URL not represented by a linked channel is kept and logged with the rule id
  only (or a generic health message). URLs are never logged.

**Downgrade:** after this cleanup, downgrading below 0.1.33 loses the legacy rule
targets (older versions read `notify_target`). Channels keep working on 0.1.33
and later.


`Store.EnsureNotificationChannel(type, target)` is the shared dedupe: the
migration, legacy rule writes (`notify_channel` / `notify_target`) and the legacy
health body all use it.
