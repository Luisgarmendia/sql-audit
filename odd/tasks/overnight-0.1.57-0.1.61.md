# Overnight releases v0.1.57 → v0.1.61 (standing mandate)

Work autonomously through five consecutive releases and publish each one on GitHub before starting the next, keeping the release sequence. The user may be unavailable overnight.

## Specs
- S1 User request (verbatim): "Mira me gustaria que hagamos como lo de ayer lanzar 5 actualizaciones de la app en toda una noche, pero debemos de definir para quebtu te quedes trabjando"
- S2 User clarification (verbatim): "Ok pero esque ahorita estos 4 puntos son de 1 actualizacion y nos faltan las demas" — the four agent-robustness items are release **v0.1.57** (already in progress); the remaining four releases below must be defined now too.
- S3 Standing night mandate: for each release v0.1.57..v0.1.61 in order: implement with bounded writers + tests/docs; verify closure suites; write Spanish `CHANGELOG.md` notes (+ embedded copy, releasesign validation); bump `Makefile VERSION`; commit; push `main`; wait `ci-linux` green; annotated tag + push; watch `Release` workflow to success; verify `gh release view vX.Y.Z` with 9 assets; only then start the next release. Report a summary per release. Do not ask the user between releases unless a genuine product decision blocks (choose the conservative documented default and record it).
- S4 Constraints: never touch the user's live services/servers/DB; use temp dirs and non-default ports for manual checks; bilingüe ES/EN parity for any UI copy (Spanish default unchanged); existing behavior/tests stay green; docs updated; no new dependencies unless necessary and justified; private material/credentials never read or printed; keep only `main` branch.

## Releases (5)
- **v0.1.57 — Agent robustness (4 items, in progress)**: early update rollback before config/logging (foreground + service), Linux agent single-instance lock per data dir, sustained Running/active requirement in installers, recovery repair respects a deliberate empty `actions` list. Doc `odd/tasks/agent-robustness.md`.
- **v0.1.58 — Agent/audit observability**:
  - Expose the agent reading mode / full-scan fallback in `AuditHealth` (proto field + agent fill + control-plane store migration/column + API response + web/desktop health detail ES/EN + tests + docs).
  - Expose a structured restart-blocker code in the agent order availability response and use it in web (`agentOrders.js`) and desktop (`remote_view.rs`) instead of parsing English messages; keep legacy message fallback for older servers; tests.
- **v0.1.59 — Coverage and performance hardening**:
  - Persistent coverage-prune cursor/position across restarts, bounded pruning independent of clock steps (clock-backwards near the 7-day window must not repeat an alert), tests.
  - Index/migration for the case-folded past-incident lookup used by rule evaluation (measure with a large synthetic workload; test); update docs/index notes.
  - Reduce agent idle CPU after a SQL Server restart with many open audit files (16-file scenario; measure and optimize polling/backoff); document before/after measurement.
- **v0.1.60 — Remaining advisory triage**:
  - SQL Server inventory with invalid names read as varbinary and failing only that database (not the whole instance; orders keep working).
  - Audit dropped and recreated → server-spec 50005 bound to old audit: handle/regenerate; test.
  - health/monitor: unreadable-record notice and real read error share `read_error` (second not notified within 10 min): separate/dedupe correctly; test.
  - store: incident of an unreadable record lists no events: include the record event association; test.
  - CI `crashingUpdateRollsBack` asserts the guard result in the log (scripts/ci/agent-service.mjs).
  - Triage any other open advisory from `odd/backlog/verifier-advisories-0.1.43.md`: fix with regression test or record a documented decision.
- **v0.1.61 — Scheduled backups and retention**:
  - Scheduled automatic backup of the control-plane database + data directory using the existing encrypted `.sqlbackup` flow (passphrase from configured environment/secret or existing backup mechanism — document choice; never log secrets), configurable schedule (daily/weekly + time in platform zone), destination directory and retention count/days; retention prunes only platform-created backups.
  - API (admin) + screens in web and desktop (parity, ES/EN), CLI/ops documentation and restore verification procedure; tests for scheduling math, retention pruning, API and UI state; docs/operations/runbooks/backup-and-restore.md updated (the runbook currently notes scheduled backups are not implemented).

## Tasks
- T1 v0.1.57 agent robustness — DONE & PUBLISHED v0.1.57 (5410364 rollback+Linux lock, 8b945da Running hold+recovery+CI guard, 463b8d3 notes, fec6fb9 bump, 37435be docs; ci 51892223018; Release 51892465193; 9 assets).
- T2 v0.1.58 observability — DONE & PUBLISHED v0.1.58 (6a94f4c reading mode+structured blocker, 445b1fc notes, 2a1cc34 bump, 4f79e14 docs; ci 51895710505; Release 51895949570; 9 assets).
- T3 v0.1.59 coverage & performance — DONE & PUBLISHED v0.1.59 (b8185f7 prune persistence/watermark/index 0044, a0b4776 named-file backoff, 6e6f3d7 notes, 3552232 bump, 63833cb docs; ci 51898765338; Release 51898998608; 9 assets).
- T4 v0.1.60 advisory triage — DONE & PUBLISHED v0.1.60 (cea0f0b proto notice, 9873088 incident unreadable, 6eac450 consoles, ae28c2b factory 50005, 39b5bc6 health notice, 4142aef inventory, 10ee09b bundle, d317d2f notes, d6d59aa bump, 7813060 docs+triage, 0b63e92 flaky guard, fd54fa8 agent notice; ci 51902884597; Release 51903134364; 9 assets).
- T5 v0.1.61 scheduled backups & retention — DONE & PUBLISHED v0.1.61 (2648853 Go backend, 2b83bf4 web UI, 34f86aa desktop UI, 6e97d57 bundle, 943aeea notes, 148f4bb bump, 6fae140 docs; ci 51906253176; Release 51906533091; 9 assets).
- T6 night closure report — done (this doc + Engram memory mirror update; only main branch; working tree clean).

## Log
- L1 "Mira me gustaria que hagamos como lo de ayer lanzar 5 actualizaciones de la app en toda una noche, pero debemos de definir para quebtu te quedes trabjando"
- L2 "Ok pero esque ahorita estos 4 puntos son de 1 actualizacion y nos faltan las demas" — plan expanded: v0.1.57 = robustez (4 puntos, en curso); v0.1.58 observabilidad; v0.1.59 cobertura/rendimiento; v0.1.60 triaje advisories; v0.1.61 backups programados + retención.
- L3 Roadmap presented in gentle_ui table overnight-roadmap; approval implied ("Ok") with the clarification above.
- L4 Night completed: all five releases published in order with ci-linux green + Release workflow success + 9 assets each: v0.1.57 (tag 37435be), v0.1.58 (4f79e14), v0.1.59 (63833cb), v0.1.60 (fd54fa8), v0.1.61 (6fae140). Only branch main; working tree clean.
- L5 Advisories triage status in odd/backlog/verifier-advisories-0.1.43.md: items 1-7, reading mode, Linux lock, idle CPU, statement_incomplete, inventory invalid names, 50005 stale spec, read_error/notice split, incident unreadable events all fixed with tests across 0.1.56-0.1.61; pre-0.1.43 skipped-rows recovery remains DEFERRED (documented). Residual doc staleness outside edited surfaces (glossary, threat-model, data-classification, architecture, controld-on-linux, deployment) notes backup manual only — future docs pass.
- L6 Limits observed during the night: GUI visual checks not executed (compile/model/SSR tests only); T-SQL generated script changes verified by generated-text/unit tests, not against live SQL Server; scheduled backup passphrase comes from CONTROLD_BACKUP_PASSPHRASE (never stored), retention is count-based only; pre-existing flaky locale test in platform_setup fixed (guards).
