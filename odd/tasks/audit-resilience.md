# Audit resilience: coverage risk, reconciliation, integrity seals and degraded exclusions (v0.1.50)

Proactive warning before audit coverage can be lost, reconciliation between what the agent delivered per audit file and what the platform stored, tamper-evident seals over stored events, and exclusion rules that retry after a temporary SQL Server problem with a correct warning-level health.

## Specs

- S1 Roadmap approved by the user (verbatim): "Todas me parecen importante y necesarias dame el flujo de trabajo para poder implementarlas y no dejar que sea mas de la 1.47 para que salga" then "A bueno sigue ese flujo hasta que tengas implementado toda la lista en el orden cronologico definido en el plan de mejoras. No pares hasta terminar todas solo dejemos lo del SIEM por si acaso." — block 0.1.50: coverage hours vs agent lag with early alert; reconciliation against audit files and integrity seal; retry reduced rules after a wait and correct health wording.
- S2 Coverage facts: the agent reports per audit path the audit file coverage: file count, oldest file creation time, total bytes, configured max file size and max rollover files (read-only, from the existing file listing and `sys.server_file_audits`). Health computes the coverage window (now − oldest file time) and compares it with how far behind the agent is; `coverage_at_risk` warning at half the window, `coverage_exceeded` critical at the full window; notifications follow existing new-reason rules; web and desktop show the new reasons with hours.
- S3 Reconciliation: the agent counts delivered events per audit file since it started and reports them with the heartbeat; the platform compares, per file, delivered rows (since the agent started) against stored events of that file received since the agent started; `GET /api/integrity/reconciliation?instance_id=` lists per file delivered/stored/difference and a summary; mismatches are visible (and documented limits: counts only files the agent reports, capped, in-memory since start).
- S4 Integrity seals: the control plane seals closed periods per instance with a SHA-256 hash chain over stored events ordered by `sequence_no`, including the previous seal hash; `GET /api/integrity/seals?instance_id=&from=&to=` lists seals; `POST /api/integrity/seal` (admin) seals a closed range on demand; `GET /api/integrity/verify?instance_id=&from=&to=` recomputes and compares (detects altered or missing stored events); seals can be exported as JSON to keep off-site; retiring/rebuilding the database breaks the chain against exported seals (documented).
- S5 Degraded exclusions: when SQL Server rejects the rule query the agent retries the full rule set after a wait (starting at 10 minutes, doubling up to 60 minutes); while reduced it reports `degraded_message` in a dedicated health field (not `last_error_message`), which the platform maps to warning `exclusions_degraded` (not critical `read_error`); the message says how many rules apply, the cause and when it will retry. Old agents that put the text in `last_error_message` still show read_error as before.
- S6 Limits measured/documented; no SQL Server change required in this version (agent code changes; update agents).

## Contract (v0.1.50)

- proto `AuditHealth` new fields (tags 11+): `uint32 audit_files`, `int64 oldest_file_unix_ms`, `int64 total_file_bytes`, `int64 max_file_size_bytes`, `uint32 max_rollover_files`, `string degraded_message`, `repeated FileProgress file_progress` with `FileProgress{string file_name, uint64 rows_delivered}` (cap 200 files, newest/non-empty first; files with 0 rows may be omitted).
- Agent: audit health collection fills coverage fields per path (listing facts + `AUDITS_SQL` extended with `max_file_size`, `max_rollover_files` from `sys.server_file_audits`); degraded state goes to `degraded_message` (not into last_error); RuleFit retries full rules after backoff; delivered rows per file tallied from delivered events (`raw.file_name`) in memory.
- Control plane: migration 0040 adds the new columns to `agent_audit_health`, `agent_file_counts(instance_id, file_name, rows_delivered, updated_at)` and `integrity_seals(id, instance_id, period_start, period_end, event_count, prev_hash, hash, created_at, UNIQUE(instance_id, period_start, period_end))`; ingest stores fields/progress; health adds reasons `exclusions_degraded` (warn, message = degraded_message), `coverage_at_risk` (warn), `coverage_exceeded` (critical) with hours in the server message; notifications for new reason kinds as today.
- API: reconciliation, seals list, seal creation (admin, closed ranges only ending <= now truncated to hour? allow any closed [from,to)), verify; JSON export of seals; viewer read.
- Web/desktop: agent health view shows the new codes with readable texts (hours for coverage; degraded rule count + retry time); uncovered codes fall back to server message (already) but add i18n for the new codes in web and desktop.
- Docs: agents README (coverage fields/reasons/limits, reconciliation, seals, degraded retry), grpc-audit.md, http.md endpoints, audit-ingestion flows, operations (verify process in docs/operations/).

## Tasks

- [x] T1 proto + agent: coverage fields, file progress, degraded_message + RuleFit retry, tests, docs (grpc). Route: proto/agent writer. Done: AuditHealth fields 11-17 with FileProgress (Go pb regenerated with buf); coverage from the folder listing and `sys.server_file_audits` limits; per-file delivered rows in memory (cap 200 per path, busy/newest first); `degraded_message` separated from `last_error_*` and RuleFit full retry backoff 10 min doubling to 60 min; tests and grpc/audit-ingestion docs.
- T2 control-plane: migration 0040, ingest/store fields+progress, health reasons+notifications, integrity seals job/API/verify/export, reconciliation API, docs, tests. Route: Go writer.
- T3 web + desktop: new health codes and coverage texts. Route: web and desktop writers.
- T4 Independent verifier; T5 notes, CI, publish v0.1.50.

## Log

- L1 "Todas me parecen importante y necesarias dame el flujo de trabajo para poder implementarlas y no dejar que sea mas de la 1.47 para que salga"
- L2 "A bueno sigue ese flujo hasta que tengas implementado toda la lista en el orden cronologico definido en el plan de mejoras. No pares hasta terminar todas solo dejemos lo del SIEM por si acaso."
- L3 Map findings: AuditHealth fields 1-10 present; listing facts exist in Tracker/cursor but not reported; rollover limits only in scripts; degraded exclusion state in RuleFit goes into last_error_message -> read_error critical; no background job for seals yet; migration last 0039.
