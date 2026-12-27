---
title: Reactive real-time updates
owner: TBD
sources:
  - control-plane/internal/stream/**
  - control-plane/internal/api/stream.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/ingest/**
  - control-plane/internal/rules/**
  - control-plane/cmd/controld/**
  - web/src/lib/eventStream.js
  - web/src/lib/eventStream.svelte.js
  - web/src/lib/realtime.js
  - web/src/lib/LiveStatus.svelte
  - web/src/lib/ToastCenter.svelte
  - desktop/src/event_stream.rs
  - desktop/src/reactive.rs
  - desktop/src/app.rs
verified: 3de4b57
status: current
---

# Reactive real-time updates

The control plane pushes state changes to the web and desktop consoles over
Server-Sent Events instead of making them depend on a periodic poll. The
transport contract, frames, event payloads and errors live in
[HTTP API § Real-time stream (SSE)](../../api/http.md#real-time-stream-sse);
this document describes how the pieces fit together and how each console
reacts to an event.

## Channel and hub

`GET /api/stream` is served by the same HTTP listener as the rest of the API
(HTTPS or loopback HTTP), with the same bearer authentication and route policy
([authentication and authorization](../../security/auth.md)). Any authenticated
role (`admin` or `viewer`) may subscribe; no new port, token or database
migration is introduced.

The server keeps one in-process, best-effort hub per `controld` process
(`control-plane/internal/stream`). Publishing is non-blocking and failures never
break the API or ingest path:

- **Monotonic ids and replay.** Every event gets an increasing id and timestamp
  (envelope `{id,type,ts,data}`). A circular buffer keeps the last 512 events so a
  reconnecting client that sends `Last-Event-ID` can replay what it missed.
- **Bounded subscribers.** Each subscriber has a queue of 64 events and the hub
  admits up to 64 concurrent subscribers. A slow subscriber does not block
  publishers: its queue is drained, it receives a `resync` event with
  `reason: "slow_consumer"` and stays subscribed for live events.
- **Replay gaps.** An unknown, non-numeric, future or too-old `Last-Event-ID`
  produces `ready` followed by `resync` (`reason: "last_event_id_expired"`); the
  console then performs a full refresh.
- **Audit coalescing.** Accepted ingest events are counted per instance and
  published as `audit.events` at most every ~500 ms, so a busy agent does not
  produce a frame per event.
- **Rules wake-up.** Ingest also notifies the alarm evaluator, which debounces
  the notification (~400 ms) and runs an early evaluation while keeping its
  regular tick.

Publish hooks run after the successful state change in the existing mutation
paths: ingest audit events and agent liveness/order/certificate transitions,
rules and baseline incidents (open/update/ack/close) and incident notes, backup
scheduler and run-now, scheduled report generation, archive day completion,
integrity seals (scheduler and manual API), settings mutations, security
mutations (tokens, sessions, MFA, LDAP), and agent revocation. A preflight
failure of a manual backup run also publishes `backup.failed`.

Event payloads are compact and never carry secrets: no passwords, tokens,
session hashes, bind passwords, statement text or raw SQL. They contain
identifiers, names, statuses, counts, timestamps and short error strings. The
complete list of event types, topics and fields is in
[HTTP API § Real-time stream (SSE)](../../api/http.md#real-time-stream-sse).

## Client behavior

Both consoles implement the same SSE consumer contract:

- **Transport.** The web console uses the browser `fetch` streaming API with the
  existing `Authorization: Bearer` header (so the bearer token works without
  cookies or `EventSource`); the desktop console streams the same endpoint with
  its existing HTTP client, TLS configuration, API base and token, on a
  background thread that never blocks the UI.
- **Lifecycle.** The stream starts once authenticated and is torn down on
  logout, session/token change or API base change, so duplicate connections are
  not left open. The desktop stream also stops when the console exits.
- **Parsing and reconnection.** An incremental parser tolerates arbitrary chunk
  boundaries, `id`, `event`, `retry`, multi-line `data` and comments. On a
  dropped connection the client waits with exponential backoff (1 s to 30 s)
  plus jitter, resumes with the last seen event id (`Last-Event-ID` header or
  `last_event_id` query), and on `resync` refreshes all data.
- **Reactive refresh.** Each event type maps to the views/data it invalidates
  (for example incidents to alarms and dashboard, backups to the backup view,
  `settings.changed` by scope, `security.changed` to tokens/sessions/audit and
  LDAP when relevant). Refreshes are debounced and guarded against overlapping
  in-flight work, replacing the previous generic poll as the primary update
  path.
- **Fallback polling.** Automatic refresh stays as a safety net: every 60
  seconds while the stream is live and every 15 seconds while it is
  disconnected or unsupported. The poll can still be turned off in the UI.
- **Live status.** Both consoles show the stream state (live, reconnecting,
  offline) so the operator knows whether updates are pushed or using the
  fallback poll.
- **Toasts.** A notification center shows dismissible toasts for incident
  opened/closed, backup finished/failed, agent offline, integrity seal failure,
  generated report and (in the web console) archive updates and resync. Toasts
  are deduplicated, expire and navigate to the related view when clicked; the
  web toast region is announced through `aria-live`. Strings exist in Spanish
  and English.

## Limitations

These are the boundaries of the current implementation, not hidden behavior:

- The hub is in-process and best-effort: it is not shared across control-plane
  processes and does not checkpoint events. Replay exists only in the 512-event
  ring; a reconnect after a longer outage gets `resync` and a full refresh.
- Agent offline is not synthesized on disconnect: `agent.status` is emitted on
  the first heartbeat/accepted event and on status transitions, plus forced
  order, certificate-renewal and revocation updates.
- Manual report export is not hooked; only scheduled report generation publishes
  `report.generated`.
- A concurrent backup conflict (`a backup is already running`, HTTP 409) does not
  publish an event.
- The offline `controld mfa-reset` CLI cannot publish events.
- There is no password-change HTTP route; LDAP bind password updates publish
  `security.changed` with scope `ldap` and action `updated`.
- The stream is authenticated when the connection opens; a token or session
  revoked later is refused on the next reconnect, but an already-open stream is
  not closed proactively by session revocation.
- Reverse proxies must not buffer responses and must keep idle connections open
  longer than the 20-second heartbeat; the server sends `X-Accel-Buffering: no`.
