# Reactive push over SSE for web and desktop consoles (v0.1.72)

## Specs
- S1 User request (verbatim): "ok mira quiero quiero que hagamos lo de el sse para que mejoremos la proactividad del sistema" (continuing odd/backlog/reactive-push.md: stop clients polling every 15s; control plane pushes state changes/notifications; server drives decisions; SSE + HTTP/JSON actions, no gRPC for operator plane).
- S2 Transport contract:
  - Endpoint `GET /api/stream` (SSE) on existing HTTP/HTTPS API; authenticated with existing operator auth (LDAP session, admin token, scoped API token; any authenticated role may subscribe). Web/desktop send existing auth headers (`Authorization: Bearer …`; web uses `fetch` streaming so bearer works; cookies if applicable). Unauthenticated = 401.
  - Query `topics=a,b` optional (comma list; empty/absent = all allowed); `last_event_id=<id>` query or `Last-Event-ID` header optional for replay. Response headers `Content-Type: text/event-stream; charset=utf-8`, `Cache-Control: no-cache, no-transform`, `Connection: keep-alive`, `X-Accel-Buffering: no`. Heartbeat comment `: ping\n\n` every 15–20s; server flushes every frame; closes on client disconnect/context cancel.
  - SSE frame: optional `retry: 3000\n`, `id: <monotonic uint>\n`, `event: <type>\n`, `data: <one-line JSON>\n\n`. JSON envelope `{"id":<uint>,"type":"<type>","ts":"<RFC3339 UTC>","data":{...}}`. On connect send `event: ready` with `{"id":<current head id>,"ts":"..."}` (no Last-Event-ID advancement needed; data may include `{"id":N}`); on replay impossible/overflow send `event: resync` `{"reason":"last_event_id_expired|slow_consumer"}` and continue live. Ring buffer ~512 events; per-subscriber bounded buffer ~64; slow subscribers get resync/drop oldest, never block publishers. Limit max subscribers (e.g. 64) with clean 503/close; clean up on disconnect.
  - Topics and event types (payloads compact, never secrets/passwords/tokens/statements/raw SQL):
    - `audit.events` (topic `audit`; coalesced ≤ every ~500ms): `{"instance_id":"..."?,"count":N}`
    - `incident.opened` | `incident.updated` | `incident.acknowledged` | `incident.closed` (topic `alarms`): `{"incident_id","rule_id","rule_name","status","event_count"}`
    - `agent.status` (topic `agents`): `{"agent_id","instance_id","status"}` (on connect/hello/disconnect/order/cert/health state change; best-effort if hooks exist)
    - `backup.started` | `backup.finished` | `backup.failed` (topic `backups`): `{"status","file","error"?,"last_run_at"}`
    - `report.generated` (topic `reports`): `{"schedule_id"?,"report_id"?,"format"?}`
    - `archive.updated` (topic `archive`): `{"date"?}`
    - `integrity.seal_created` | `integrity.seal_failed` (topic `integrity`): `{"instance_id"?,"hour"?,"error"?}`
    - `settings.changed` (topic `settings`): `{"scope":"timezone|backup|archive|report|smtp|ldap|health|channels|delivery|general"}`
    - `security.changed` (topic `security`): `{"scope":"session|token|mfa|ldap|password","action":"created|updated|revoked|deleted"}`
    - `resync` (always delivered): `{"reason":"..."}`
  - Best-effort in-process hub (single-node embedded SQLite today); publish after successful state change; failures must never break existing API/ingest behavior.
- S3 Backend: hub + `/api/stream` handler + publish hooks in existing mutation paths (ingest audit events → coalesced audit.events; incident open/update/ack/close; backup scheduler/run-now start/result; report generation; archive day; integrity seal created/failed; settings mutations; security mutations tokens/sessions/MFA/LDAP) + wake alarm evaluator on ingest (debounced, if safe; preserves semantics/tests) ; tests (auth, frames, headers, heartbeat seam, topic filter, Last-Event-ID replay/resync, slow client/cleanup, hooks payloads). Flat HTTP APIs unchanged; additive.
- S4 Web: shared SSE client (fetch streaming + incremental parser + reconnect backoff+jitter + Last-Event-ID) started when authenticated; topic mapping; replace 15s polling as primary with SSE-triggered refreshes (debounced) for Panel/overview/dashboard, incidents/alarms, audit events list/counters, agents, backups/settings/security/session revocation; keep slow fallback polling (60s) while live and normal fallback when disconnected; live status indicator; toast notifications (aria-live, dismiss, click navigates) for incident opened/closed, backup finished/failed, agent offline, integrity/archive/report events as relevant; ES/EN i18n parity; tests (SSE parser partial/multiline/id/retry, backoff, topic/invalidation model, toast model/SSR, existing suite).
- S5 Desktop: Rust streaming SSE client (`ureq` existing TLS config/API base/token; background thread; incremental parser; reconnect backoff+jitter, Last-Event-ID; stop on logout/exit/rebase), sends events to GPUI via channel; integrate with app update loop: trigger existing refresh routines for affected views, slow/disable 15s polling when live with fallback, live status label in status bar, in-app toast/notification center (dismiss, click navigates) with ES/EN i18n; tests (parser chunks/multiline/id/event/retry, backoff, URL/headers/auth, event-to-refresh mapping/toast model; cargo test lib/bin/TUI). Never block UI thread; no busy loops; no secrets logged.
- S6 Release: docs (`docs/api/http.md` stream endpoint, features realtime, architecture; README/site docs maybe later), CHANGELOG notes + Makefile 0.1.72, rebuild web bundle, closure suites (Go/desktop/web/agent) and publish (CI/tag/Release/9 assets). Parent owns.

## Tasks
- T1 (S2, S3) Backend Go hub + `/api/stream` + hooks + alarm wake + tests. Allowed control-plane/internal/**, control-plane/cmd/controld/**.
- T2 (S4) Web SSE client, reactive refresh wiring, toasts/status, i18n + tests. Allowed web/src/**, web/test/**.
- T3 (S5) Desktop SSE client, reactive refresh wiring, toasts/status, i18n + tests. Allowed desktop/src/**.
- T4 (S6) Docs/notes/bundle/suites/publish. Parent.

## Log
- L1 User request S1; contract S2-S6 and tasks T1-T4. Supersedes odd/backlog/reactive-push.md for implementation details.

- L2 v0.1.72 published: commits 3a7c46e (web SSE), 5718f5f (desktop SSE), 215d2f2 + 3de4b57 (backend SSE + bundle), 8333bb9/e895d6b/421b061 (notes/bump/docs); CI green on 421b061; tag v0.1.72; Release success 16m34s; gh release v0.1.72 9 assets verified.
