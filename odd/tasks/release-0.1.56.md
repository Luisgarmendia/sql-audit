# Release v0.1.56: parity polish and release

Ship the bilingual ES/EN work, the sanitized history, the web/desktop parity features and the small polish items as release v0.1.56, and clean up parity leftovers.

## Specs
- S1 User choice (ask_user_choice answer): "Publicar v0.1.56 + pulido" — cut the release with the parity changes and close polish details: visual pass, Tab in the scheduled-reports form, "Correo" in ES, and show `statement_incomplete` in the desktop event detail.
- S2 Polish items (from the parity closure review):
  - Desktop event detail must surface `statement_incomplete` (and its notice) like the web event drawer (`web/src/lib/statementParts.js`, `EventDrawer.svelte`); API field `statement_incomplete` exists (`control-plane/internal/api/handler.go:538-539`).
  - Scheduled-reports form (`desktop/src/app/report_schedules_view.rs`/`report_schedules_model.rs`) supports Tab/Shift+Tab keyboard cycling through its fields/controls (conditional fields included), consistent with desktop form focus patterns.
  - Schedule channel picker shows Spanish "Correo" for email (mirroring web wording) while EN stays "Email"; other channel-kind labels stay consistent.
- S3 Regression: all suites stay green (desktop cargo test lib+bins, go test ./..., go vet, web tests, agent workspace); Spanish default unchanged elsewhere.
- S4 Release v0.1.56 per `docs/operations/release.md`: CHANGELOG.md strict Spanish `## [0.1.56] - 2026-12-26` section covering the bilingual ES/EN feature, history/name neutralization (without employer name), web/desktop parity features, and fixes; copy to `control-plane/internal/update/CHANGELOG.md`; `Makefile VERSION ?= 0.1.56`; validate with releasesign; commits mirror history (`docs: release notes for 0.1.56`, `chore(release): bump version to 0.1.56`); push main, tag annotated `v0.1.56`, push tag, watch `Release` workflow to success, verify `gh release view v0.1.56` 9 assets.
- S5 Close with only `main` branch; update `odd/tasks/release-0.1.56.md` and Engram mirror; visual smoke of the new desktop features/web Integrity view is attempted and its limits reported.

## Tasks
- T1 Desktop polish: statement_incomplete in event detail; scheduled-reports form Tab cycling; channel "Correo" ES label. (S2, S3) — done (b97fe68; lib 376 + bin 363)
- T2 Release 0.1.56 notes + bump + validation. (S4) — done (notes/changelog copy/Makefile; releasesign ok 18 versions; date 2026-12-25)
- T3 Push main, tag v0.1.56, watch Release workflow, verify gh release. (S4) — done (main ce989ce; ci-linux run 51884900757 green; tag v0.1.56; Release run 51885158532 success; gh release v0.1.56 with 9 assets)
- T4 Closure: feature doc + memory + visual smoke report. (S5) — done (web Integrity verified at 1920x1080 via demo server screenshot; desktop GUI launched 1442x901 but screen capture returned black in this environment, so desktop visual relies on compile+model tests; only main branch local+remote)

## Log
- L1 User selected: "Publicar v0.1.56 + pulido" (release with parity + visual pass, Tab in scheduled-reports form, Español "Correo", desktop statement_incomplete).
- L2 State at start: main 489c7e3 clean, v0.1.55 published before parity; parity 9/9 done; advisories/backlog left untouched.
- L3 T3 done: ci-linux green on ce989ce, tag v0.1.56 pushed, Release workflow 51885158532 success, release URL https://github.com/Luisgarmendia/sql-audit/releases/tag/v0.1.56 with 9 assets (latest.json, latest.json.sig, installer exe + sha + manifest, agent tgz + sha, controld tgz + sha).
- L4 T4 visual smoke: demo controld on 127.0.0.1:18080 served new bundle; headless Chrome 1920x1080 at ?view=integrity&instance=sql-dev-01 rendered nav entry Integridad, selector SQL-DEV-01, summary Sellos 0/ultimo —/horas 0, hints i/s/v/r, buttons Sellar ahora/Exportar JSON/Verificar, reconciliacion text. Desktop GUI built and launched (title SQL Audit — Plano de control, 1442x901) against demo server; screenshot capture black (GPUI surface not capturable here) -> visual verification limited to web; desktop covered by lib 376 + bin 363 tests and release build compile.
