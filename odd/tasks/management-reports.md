# Management reports
A "Informes" section to understand and decide: activity per user and per instance, prepared risk queries, day/hour trends, saved decisions and CSV/PDF export, in web and desktop.

## Specs
- S1 User request (verbatim): "Que mas podemos hacer, proque me gsuataria una seccion de repostes gerenciales y que pueda tomar deciones o ver intrucuones ver lo quebhace un usuairo por instancia o global". Decisions: all four report parts; "CSV y PDF en esta versión"; "Web y escritorio".
- S2 Report per user: GET /api/reports/principal?principal=&from=&to=&instance= returns summary: total events, per category, top actions/objects/databases/client hosts, successful and failed logins, ddl/permission/admin counts, first/last seen, per-instance breakdown and a per-day series. principal supports exact value or a glob (matches like Noise rules, escaped).
- S3 Report per instance: GET /api/reports/instance?instance=&from=&to= returns totals, per category, top principals, top objects, failures, and a per-day series.
- S4 Prepared risk queries: GET /api/reports/risk?preset=&from=&to=&instance= with presets: brute_force_success (failed logins for a principal+host followed by a successful login within 5 min), off_hours_permission_change (permission/admin category outside Mon-Fri 08:00-18:00 server local time, timezone configurable, default America\/Mexico_City or the host timezone), ddl_by_non_dba (DDL by principals not in a configurable allowlist of DBA principals, default empty), first_access_sensitive (first event on a table marked sensitive in inventory for that principal), xp_cmdshell_use. Each returns rows with event id, time, instance, principal, host, object, action and a short reason; bounded (limit 500) with total count.
- S5 Trends: per day and per hour series included in S2\/S3 with the previous period comparison (same length immediately before `from`), showing the percent change per category.
- S6 Decisions: additive migration `report_decisions(id, scope principal|instance|risk, subject, range_from, range_to, status revisado|justificado|requiere_accion, comment <= 2000, author, created_at)`; POST /api/reports/decisions (admin), GET with filters (scope, subject, status, pending only), DELETE by id (admin). Reports include the latest decision for their subject. The UI shows the status chip and lets you set or change it with a comment.
- S7 Export: GET /api/reports/export?kind=principal|instance|risk|trends&format=csv|pdf plus the same filters. CSV is UTF-8 with a header and localized numbers neutral. PDF flows: sections flow, no forced page per section, with the SQL Audit wordmark, the report title, the generated timestamp, range, previous period and filters, and the tables; generated server-side without a new dependency if practical (a small text PDF writer), otherwise with the smallest existing-compatible library (new dependencies need review). Both are generated from the same data as the screen so they never disagree. Filenames include the kind and range.
- S8 UI (web and desktop): "Informes" view with a range bar (hoy, 7 d, 30 d, rango personalizado), instance filter, and tabs Usuario (principal search), Instancia, Actividad para revisar (preset list with counts), Tendencias (day/hour chart + comparison) and Decisiones (filtered list of saved decisions with jump to the report). Each tab has Exportar CSV \/ PDF. Rows open the audit log filtered. Admin-only actions (decisions) are hidden for viewers.

## Tasks
- P1 S2,S3,S4,S5,S6 control plane: report queries + decisions API (migration) — pending (Risk: item 1 for the migration; verifier)
- P2 S7 control plane: CSV + PDF export (dependency decision) — pending (after P1)
- P3 S8 web UI — pending (after P2)
- P4 S8 desktop UI — pending (after P2, parallel with P3)

## Log
- L1 (S1 verbatim above)
- L2 Context: audit_events columns (occurred_at, instance_id, database_name, category, action, principal, client_host, object_name, success, session_id, sequence_no, statement, application_name), inventory sensitivity labels, statement text. Existing FTS5 index (q, statement_q), event filters, incidents and notes patterns to reuse.
