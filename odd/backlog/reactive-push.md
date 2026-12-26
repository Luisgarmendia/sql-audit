# Backlog: reactive push (SSE) for web/desktop consoles

Status: planned after current work (deferred by user: "Dale eso despues de lo estamos ahorita").
Decision: do NOT move the operator API (web/desktop/TUI) from HTTP/JSON to gRPC. Keep HTTP/JSON as canonical operator API and agent gRPC mTLS unchanged; add server push with SSE so clients stop polling every 15s and the control plane drives updates/notifications.

## Goal
The control plane (`controld`) pushes state changes/notifications to web and desktop consoles over a persistent connection; clients do initial snapshot + subscribe and only refresh what changed. Server remains the source of truth (alarms, incidents, backups, agents, integrity).

## Proposed design
- **Transport**: `GET /api/stream` Server-Sent Events over existing HTTPS; actions/reads remain HTTP/JSON. Web `EventSource`/fetch streaming; desktop Rust blocking stream thread to UI channel; TUI optional later. Proxies: `text/event-stream`, `Cache-Control: no-cache`, `X-Accel-Buffering: no`, ping ~20s.
- **Auth**: same LDAP session/API token/admin token rules; topic filtering by role/scope; revoke closes stream; cap streams per session/total. Web token auth may need fetch-stream with Authorization header (EventSource lacks headers) or session cookie; decide at implementation.
- **Envelope**: compact JSON `{id, type, ts, topic, data}`; SSE `id:` for `Last-Event-ID`; bounded replay/backlog or `resync` event when slow client missed events; coalesce high-volume topics (e.g. audit events max ~250–500ms summary).
- **Topics/events**: `incident.opened|updated|acknowledged|closed`; `event.ingested` (coalesced); `agent.status`; `backup.started|progress|finished|error`; `report.generated`; `archive.day_archived`; `integrity.seal_created|failed`; `settings.changed`; `session.revoked` / `token.revoked` (client logs out immediately); `update.available`.
- **Server-triggered actions**: alarms rules evaluated on ingest (debounced) not only 30s tick; backup/report/archive progress published as they run; notification toasts in web/desktop (optional OS notifications on desktop).
- **Client behavior**: initial snapshot then subscribe; on event invalidate/refetch or patch affected view; visible connection status ("live/reconnecting"); exponential backoff with jitter; slow fallback polling (60–120s) for reconciliation only; pause/close when tab/window hidden where useful; manual refresh remains.
- **Limits**: in-memory hub (single-node embedded SQLite today); non-blocking send, bounded buffers; drop+resync for slow consumers; no HA bus yet.

## Phases
1. Backend hub + `/api/stream` SSE (auth, topics, ping, Last-Event-ID/resync, limits) + publish hooks in ingest/alarms/backups/agents/reports/integrity/settings/security; tests.
2. Web: replace polling on Panel, Alarmas, Registro de auditoría, Agentes, Backups/Ajustes health with snapshot+SSE invalidation + toasts; fallback polling; status.
3. Desktop: stream client + UI events; same views/toasts; update status bar; remove 15s loops where covered; TUI can keep polling.
4. Optional later: WebSocket or Connect/gRPC only if bidirectional streaming (live log tail/terminal) or unified typed protocol for all clients is needed.

## Open questions
- Web auth mode for SSE with API token (fetch stream vs one-time ticket vs cookie); exact resync/backlog size; rate/coalescing constants; which notifications also open OS notifications on desktop; whether alarm evaluation on ingest changes throttle/semantics (document in CHANGELOG/ADR).
