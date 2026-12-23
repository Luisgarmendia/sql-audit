# No alarm spam after an incident is acknowledged or resolved
A group that keeps breaching after its incident was handled must not open a new incident (and notify) for every event; it reopens only once the condition has really cleared and breaches again.

## Specs
- S1 User request (verbatim): "hay un problema con las alertas mira ya e resuelto varias y como que las vuelve y vuelve a evaluar, no deberia si ya fueron contempladas en una alerta mira si tengo 10 fallos y el 11 vuleve a contar y me espamea cada uno en vez de volver a empezar despues de reconocida".
- S2 Sticky resolution: after an incident for rule+group is resolved (manually or by the engine), the engine does not open a new incident for that rule+group while the group keeps breaching continuously (the sliding window still has matching events). It reopens only when the group has cleared at least once (one evaluation with no matching events, or a full window without events) and breaches again afterwards. Acknowledged incidents stay active as today (no new incident while active) and are never reopened as new ones.
- S3 Visible state instead of silence: while a resolved group keeps breaching, the engine does not create incidents but records it: the resolved incident's event_count/last_event_at keep being updated (or a "reopened_count" style field) so the operator sees "sigue ocurriendo: N eventos desde el cierre" in the Alarms detail, and the instance health/dashboard show the count of "grupos en brecha continua después de resolver" (e.g. a warn reason or a dashboard line). No new notification for it.
- S4 Escalation guard: if the group keeps breaching for a long time after resolution (e.g. more than 24 h), one new notification (not one per event) is sent saying it is still happening; configurable constant, documented.
- S5 Count semantics: the incident detail shows events since the incident opened and, when acknowledged/resolved, events since that action ("desde reconocimiento", computed with the stored acknowledged_at/resolved_at) so the counter reads "empezó de nuevo" after the action as the user expects.
- S6 Tests: continuous breach after resolve opens no new incident and sends no notification; clearing then breaching opens a new incident with one notification; ack keeps one incident; 24 h still-breaching sends exactly one extra notification; count-since-action values.

## Tasks
- R1 S2,S3,S4 engine reopen suppression + escalation + store support (latest incident per group, update resolved incident counters) — pending
- R2 S5,S3 API/UI counters (incident detail, alarms list, dashboard) web + desktop — pending (after R1)

## Log
- L1 (S1 verbatim)
- L2 Cause (read engine.go:60-105): evaluateRule only lists open/acknowledged incidents; a manually resolved incident is invisible, so a still-breaching group is reopened and notified on the next tick (one message per tick until silenced).
- L3 Verifier R1: S2 UNMET (blocker): a below-threshold dip with matching events still in the window is treated as a clear (CountGroups only returns >= threshold groups) → second incident + notification. Should-fix: a full clear window that passes between evaluations is missed (interval > window). Notes: resolved scan LIMIT 500 can permanently continue an old incident; LogNotifier ignores Subject so the escalation logs as a new opening. Fix: decide clear from ANY matching event in the window (new store count with min 1), keep escalation, make LogNotifier use Subject when set; add the verifier tests.

# Split statements (SQL Server writes one statement as several audit events)
User decision L4: improve this in this version (S7–S10).

## Specs
- S7 Detect parts: parts of one statement are audit events with the same occurred_at (event_time), session_id and transaction (raw transaction_id when present), with contiguous sequence numbers. The detection runs in controld at read time (no agent or proto change): group key = (occurred_at, session_id).
- S8 View the joined statement: the event detail offers "Sentencia completa: N partes" and a button that shows the parts concatenated in sequence order, separated by a newline. API: GET /api/events/{id} gains additive `parts` [{id, sequence_no, statement, is_this}] and `joined_statement` (bounded, e.g. max 64 parts and 256 KiB), computed from the stored events (same occurred_at + session_id, contiguous sequence numbers starting at or before this event).
- S9 Count statements, not parts: incident detail and the events summary show "eventos · sentencias distintas", where distinct statements = COUNT(DISTINCT occurred_at || '|' || session_id) over the incident's events (additive fields `distinct_statements` in /api/incidents/{id} and /api/incidents/{id}/breakdown); the alarms list keeps event_count as is but the detail shows both.
- S10 Mark in the list: an "⋯" marker on event rows that are part of a split statement (more than one event with the same occurred_at + session_id), in the audit log table and the incident related-events table; marker has a title "parte de una sentencia partida".
- S11 Web and desktop UIs show S7–S10 with ES/EN texts; the joined view is read-only and clearly labelled as reconstructed from the audit parts.

## Tasks
- R3 S7,S8,S9 control plane: parts/joined statement in the event detail, distinct statement counts, part marker flag in event list items — pending
- R4 S10,S11 web UI — pending (after R3)
- R5 S10,S11 desktop UI — pending (after R3)
