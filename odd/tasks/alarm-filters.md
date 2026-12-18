# Alarm filters and statement capture
Make alarm rules filterable by object, application, principal, database, host, outcome and (later) statement text.

## Specs
- S1 User request (verbatim): "quiero mejorar lo de las alarmas, porque no puedo filtrar por consulta, objeto aplicacion,statement o algo por el estilo que podemos haver para mejorar eso"
- S2 Decision (user, 2026-12-17): "Las dos, primero la rápida" - extend the filter with data already ingested first, then capture the statement text.
- S3 Filter contract (T1): `alarm_rules.filter` stays a JSON object, backward compatible. Existing keys keep their current meaning and matching. New keys: `object`, `application`, `principal`, `action`, `category`, `database`, `instance`, `client_host` (text) and `success` (boolean). Text values match the stored event fields case-insensitively; empty string means no constraint. A text value may also be an operator object with exactly one of `eq`, `contains`, `prefix`, `ne`, `in` (array of 1-20 non-empty strings): `{"object":{"contains":"Clientes"}}`. Unknown keys, unknown operators, wrong types or empty `in` are rejected with 400 and a message naming the key. Matching combines keys with AND; `in` is OR within the key. The rule preview endpoint and alarm evaluation use the same matcher. Existing stored rules keep working unchanged.
- S10 Edit contract (user report, 2026-12-17: "no puedo editar las reglas"): `PUT /api/alarm-rules/{id}` (admin) accepts the same body as POST (name, filter, group_by, threshold, window_seconds, notify_channel, notify_target, enabled) and returns 200 with the updated rule; 404 for an unknown id; 400 with the same validation as create; `created_at` is preserved and the existing PATCH (enabled/silence_minutes) and DELETE stay. Web and desktop show an Edit action on every rule that opens the existing form prefilled (including its filter conditions and preserved unknown keys) and saves with PUT, keeping the current toggle actions.
- S9 Refined filter contract (user, 2026-12-17): the filter value for a text key may also be an array of 1 to 8 operator objects, combined with AND: `{"statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}]}`. New operators: `suffix`, `not_contains`, `not_prefix`, `not_suffix`, `not_in` (1-20 non-empty strings). A negated operator (`ne`, `not_in`, `not_contains`, `not_prefix`, `not_suffix`) matches only when the event field exists (non-empty after trim) and the value does not satisfy the positive form; an absent field never matches a negation. This applies to `ne` too (it previously matched absent fields), documented as a deliberate change. Positive operators keep absent = empty text. An empty array, more than 8 conditions or a repeated operator in one array is rejected with 400. The rule preview and evaluation use the same matcher, and web and desktop forms allow adding and removing several conditions per key.
- S4 Statement capture contract (T4, later): the agent sends the statement text per event (optional, truncated to 4096 UTF-8 bytes with a marker when cut), stored in `audit_events`, exposed in the event detail, and filterable with `{"statement":{"contains":"DROP"}}`. Requires an agent update.

## Tasks
- T1 S3 Go: filter schema validation, matcher for the new keys and operators, preview/evaluation reuse, tests - route: Go writer - pending
- T2 S3 web: rule form fields for the new filter keys and operators with validation and preview - route: web writer - pending
- T3 S3 desktop: same in the GPUI rule form - route: desktop writer - pending
- T4 S4 Go + agent: statement in proto, agent mapping with truncation, migration, detail and filter - route: proto + agent + Go writer - writer done (proto field 18, agent mapping with truncation and encoded-size batch split, migration 0013, ingest/store/detail and `statement` alarm filter key; tests green), independent verify pending
- T5 S4 web + desktop: statement field in the rule form and event detail - route: web + desktop writers - pending
- T6 independent verification of T1-T5 - route: verifier - pending

## Log
- L1 S1 request received.
- L2 S2 decision: both improvements, quick one first.
- L3 S3 contract written by the parent from the available event fields (object, application, principal, action, category, database, instance, client_host, success). Statement does not exist yet in the contract or storage (S4).
- L4 S4 T4 decisions: the 4096-byte cap applies to the statement content and the 12-byte ` [truncated]` marker is appended after it, so a cut statement is at most 4108 bytes; the agent keeps the longest encoded event prefix under the 4 MiB gRPC limit (always at least one event) before each ReportEvents call.
