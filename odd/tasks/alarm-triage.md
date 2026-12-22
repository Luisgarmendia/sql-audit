# Alarm triage: incident detail, related events and activity
Turn the basic incident list into a triage experience in web and desktop: expandable incident detail with related events, breakdown, activity/notes, quick actions, open-alerts badge and links in notifications.

## Specs
- S1 User request (verbatim): "revisemos el modulo de alertas pra ver como podemos mejorar el sistema, porque por ele momento solo es una gestion basica y me gustaria una mayor interacion al desplegar la alerta mostrar los eventos relacionados y demas cosas necesarias"
- S2 Incident detail API: `GET /api/incidents/{id}` returns the incident plus a rule snapshot (name, filter, group_by, threshold, window_seconds, silence_minutes, notify_channel), the group key parsed into an object (e.g. {"principal":"ZAMORANO\\x","client_host":"172.16.1.9"}), the evaluated time range (from = opened_at - window, to = closed_at or now), notified_at, and activity (S5). 404 for unknown id; same auth as other incident routes.
- S3 Related events (user decision: "Calcularlos al consultar (recomendado)"): `GET /api/incidents/{id}/events?limit=&offset=` returns the audit events matching the rule filter AND the incident group values within the S2 range — the same conditions the engine counts — newest first, paginated like /api/events, with `format=csv` for export. `GET /api/incidents/{id}/breakdown` returns top 5 actions, objects, databases, client hosts and principals within those events plus a per-minute count series over the range with the threshold. No schema change for S3.
- S4 Exact jump to the audit log: `/api/events` gains `principal` and `client_host` filters (exact match) so "Abrir en Registro de auditoría" from an incident applies rule filter + group values + range without losing fields. Existing parameters unchanged.
- S5 Activity: record who acknowledged/resolved and when (`acknowledged_by`, `acknowledged_at`, `resolved_by`, `resolved_at`; user = session display name or "token de administrador"; engine auto-resolve recorded as "sistema"), and team notes (`POST /api/incidents/{id}/notes` {text ≤ 2000 chars}, listed in S2 detail with author and time). Viewers can read; only admins can ack/resolve/add notes (follow existing role policy for incident actions).
- S6 Quick actions from the detail: acknowledge, resolve, silence the rule for N minutes (existing PATCH silence_minutes), create a noise exclusion from the incident group (existing noise/exclusions API; prefill principal/host/action from the group), edit rule, export related events CSV/JSON.
- S7 Open-alerts badge: the "Alarmas" item in the sidebar (web and desktop) shows the count of open (not acknowledged) incidents, refreshed with the normal refresh cycle; hidden when 0.
- S8 Notifications (email, webhook, slack, log) include the incident id; when a public console URL is configured include a link to the incident; webhook JSON gains `incident_id` (additive).
- S9 UI (web and desktop, user decision "Escritorio y web"): selecting/expanding an incident opens a detail panel with header (rule, status, group chips, opened/last/closed, duration, peak vs threshold, window, notified via), related events table (paginated, row opens event detail), breakdown (tops + mini chart with threshold line), activity + notes input, and the S6 actions. Keyboard: Enter opens/closes detail; existing a/x keys keep working.

## Tasks
- T1 S2,S3,S4 control plane: incident detail, related events (+csv), breakdown, events principal/client_host filters — pending
- T2 S5 control plane: attribution columns + notes table (migration) + endpoints — pending (after T1; Risk: item 1, own commit)
- T3 S8 control plane: incident id/link in notifications — done (this commit; --public-url / CONTROLD_PUBLIC_URL)
- T4 S6,S7,S9 web UI — pending (after T1–T3)
- T5 S6,S7,S9 desktop UI — pending (after T1–T3; parallel with T4)

## Log
- L1 "revisemos el modulo de alertas pra ver como podemos mejorar el sistema, porque por ele momento solo es una gestion basica y me gustaria una mayor interacion al desplegar la alerta mostrar los eventos relacionados y demas cosas necesarias"
- L2 Map (explorer, spot-checked): alarm_incidents has no event link (rule_id + group_key + opened_at/last_event_at only); event_count is overwritten with the current window count; no GET /api/incidents/{id}; /api/events has no principal/client_host filter; no ack attribution or notes; notifications carry no incident id; web and desktop have list + ack/resolve only. Engine: store/alarms.go CountGroups + store/alarm_filter.go alarmFilterConditions; group_by columns principal, instance_id, database_name, client_host, action; notify in rules/notify.go.
- L3 Decisions: scope = all four blocks (detail + related events + breakdown; activity + notes; extra actions; badge + notification link); events "Calcularlos al consultar (recomendado)"; platforms "Escritorio y web".
