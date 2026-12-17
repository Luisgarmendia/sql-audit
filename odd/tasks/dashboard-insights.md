# Dashboard insights
Make the panel more informative: trends, breakdowns, recent alarms and fleet health, in both consoles.

## Specs
- S1 User request (verbatim): "[Image #1] creo que este panel debe de ser mas informativo"
- S2 Decision (user, 2026-12-17): implement all four packages (A metrics with trends, B breakdowns, C alarms, D fleet health) in both consoles (web and desktop).
- S3 API contract (T1): `GET /api/dashboard?range=1h|24h|7d|30d|all` keeps its current fields and adds, additively (JSON arrays always `[]`, never null):
  - `previous`: `{events, failed, failed_logins, ddl, permission_changes}` for the immediately preceding window of equal length, or `null` when `range=all`. The UI computes the delta.
  - `by_database`: up to 10 `{instance_id, database_name, count}` ordered count desc then instance and database asc.
  - `top_objects`: up to 10 `{object_name, count}` from non-empty `object_name`, ordered count desc then name asc.
  - `top_applications`: up to 10 `{application_name, count}` from non-empty `application_name`, ordered count desc then name asc.
  - `recent_incidents`: up to 5 `{id, rule_id, rule_name, status, group_key, event_count, opened_at, last_event_at}` for open or acknowledged incidents ordered `last_event_at` desc.
  - `agents_by_version`: `{version, count}` ordered count desc then version asc (empty version rendered as "desconocida" by the UI).
  - `certs_expiring_30d`: count of non-revoked client certificates whose `not_after` falls within the next 30 days.
  - `instances_without_inventory`: up to 10 `{instance_id, name}` for instances with no stored inventory rows, ordered by name.
  All aggregates respect the existing instance/database/range scope parameters and stay bounded single queries; the response stays viewer-readable.
- S4 Web (T2): the Dashboard view shows each counter with its delta versus `previous` (arrow, sign and percentage, neutral when the previous value is zero or `previous` is null), the breakdown lists (clickable to the audit log with the matching filter where the existing filters support it: database, object; application only if a filter exists, otherwise not clickable), the recent incidents list (click opens Alarmas with that rule), and a fleet-health block (versions, certificates expiring, instances without inventory). Empty states say there is no data instead of showing zeros misleadingly. ES/EN strings, both themes, accessible.
- S5 Desktop (T3): the same content in the GPUI Panel: counters with deltas, breakdown lists with keyboard navigation to the audit log, incidents (Enter opens Alarmas), and fleet health. Spanish labels, theme() colors, no global shortcut collisions.
- S6 Verification (T4): independent verifier for T1-T3 (API shape and scoping, empty states, UI wiring, no regressions).

## Tasks
- T1 S3 Go: dashboard aggregates, previous window, breakdowns, incidents, fleet health, tests - route: Go writer - pending
- T2 S4 web: panel with deltas, breakdowns, incidents, fleet health - route: web writer - writer-done
- T3 S5 desktop: same in GPUI - route: desktop writer - pending
- T4 S6 independent verification - route: verifier - pending

## Log
- L1 S1 request received with a screenshot of the desktop Panel.
- L2 S2 decision: all packages A-D, both consoles.
- L3 S3 contract written by the parent. Data limits: `agents_by_version` and certificate expiry come from existing tables; instances without inventory are detected from `inventory_tables`; breakdowns use `audit_events` columns already indexed by instance and time.
