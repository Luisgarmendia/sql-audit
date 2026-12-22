---
title: Notification channels
owner: TBD
sources:
  - control-plane/internal/store/notification_channels.go
  - control-plane/internal/store/migrations/0019_notification_channels.sql
  - control-plane/internal/api/notification_channels.go
  - control-plane/internal/rules/deliver.go
  - control-plane/internal/rules/teams.go
  - control-plane/internal/rules/notify.go
status: draft
---

# Notification channels

Named, reusable places where SQL Audit notifies: `email`, `webhook`, `slack`
and `teams`. This page covers the channel store, the admin API and the delivery
path (stage C1 of `odd/tasks/notification-channels.md`). Routing alarm rules and
audit health notifications through channels, the delivery history and the UI
come in later stages; until then alarm rules keep their `notify_channel` /
`notify_target`.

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

See "Notification channels" in `docs/api/http.md`.
