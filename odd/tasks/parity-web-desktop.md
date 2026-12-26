# Web and desktop feature parity

Bring the web console and the desktop console to feature parity in both directions: everything the web does, the desktop does, and everything the desktop does, the web does.

## Specs
- S1 User request (verbatim): "Ok hagamos que todo lo que hace la web lo haga el destop y viseversa"
- S2 Prior comparison (accepted as the starting gap list): web-only features missing in desktop — (a) maintenance windows administration (create/edit/delete), (b) scheduled reports administration (create/edit/delete/download latest), (c) signed evidence package download from the audit log, (d) command palette, (e) manual agent bundle download (desktop already downloads the installer). Desktop-only / partial in web — (f) Integrity as a dedicated first-class view (web currently exposes it only as a panel inside Agents).
- S3 Parity rule: each added feature mirrors the behaviour of its original console: same HTTP API endpoints, same admin/viewer permissions and disabled states, same validations/error surfacing, same destructive confirmations, same data shown. Both consoles stay bilingual ES/EN (Spanish default unchanged, English complete) for all new copy; new UI copy uses the existing i18n tables/pattern with parity tests.
- S4 No regressions: existing behaviour and tests in both consoles stay green; new tests cover the new screens/logic (API builders, validation, state transitions, rendering/units feasible in each UI). Closure suites: desktop `cargo test` (lib + all bins), `go test ./...` where touched, web `node --test` tests, `cargo fmt --check`/clippy on touched crates.
- S5 Docs: update operator/feature docs that describe the parity gap (desktop console docs / docs/features/reports etc. that say the screens are web-only), and mention the new web Integrity view where relevant.

## Tasks
- T1 Desktop maintenance windows admin (AlarmPane::Maintenance: list/states, create/edit, inline delete, viewer gating, zone/UTC datetime, API CRUD, maintenance i18n table) — done (97626f6; lib 365 + bin 334)
- T2 Desktop scheduled reports admin ("Programados" panel in Reports: list cards, admin form/validation, toggle, delete, latest download, channels, viewer gating, report_schedules table) — done (8c7aa85; lib 373 + bin 345)
- T3 Desktop signed evidence download (audit panel with v shortcut + filters, incident action, /api/evidence, filename fallback, evidence table) — done (14eb5fe; lib 368 + bin 340)
- T4 Desktop manual agent bundle download (agent-bundle endpoint + prompt action beside installer) — done (0d63ca6; lib 358 + bin 326)
- T5 Desktop command palette Ctrl/Cmd+K (35 commands mirroring web incl. 30d range + auto-refresh toggle; palette table; overlay/input) — done (49a4d3d; lib 373 + bin 357)
- T6 Web Integrity first-class view (?view=integrity, nav item, selector, missing-hours, summary, refresh, i/s/v/r shortcuts, entry points navigate, export JSON kept) — done (f1b3191; web 419 tests, bundle rebuilt)
- T7 Docs + closure verification — done (docs parity claims updated; closure suites all exit 0: desktop cargo test lib+bins, go test ./..., go vet, web 419 tests, agent cargo test --workspace)
- T8 Desktop seals JSON export in Integrity view (e shortcut, /api/integrity/seals?instance_id=...&format=json, fallback filename, save flow) — done (0eab7c6; lib 375 + bin 358)
- T9 Logs auto-refresh pause + integrity hint (e exportar JSON, paused copy ES/EN) — done (18f4ed3; lib 375 + bin 359)

## Log
- L1 "Ok hagamos que todo lo que hace la web lo haga el destop y viseversa"
- L2 Gap list from the earlier comparison (table web-vs-desktop): maintenance windows admin, scheduled reports admin, signed evidence download, command palette, manual agent bundle (web-only); Integrity dedicated view (desktop-only; web panel inside Agents).
- L3 Mapping (explorer): web-only features confirmed with contracts; desktop Integrity lacks web export JSON (T8 added); web Integrity lacks desktop selector/missing-hours/summary/refresh/shortcuts (covered T6); web exposes 31+3 palette commands; desktop only local-log-folder setting is impossible in browser. T4 done 0d63ca6; T6 done f1b3191.
- L4 T1 writer my3oz34f cancelled at 45 turns/115 tool calls with partial edits; compile errors: format.rs tests cannot see private tegucigalpa/new_york helpers, maintenance_window_body_value private used by api.rs/maintenance_view; resumed continuation my3q2sef-1-tont to finish and verify.
- L5 T4/T6/T1/T3/T2/T5/T8/T9 implemented and committed on main in sequence; docs updated with parity claims and desktop-local log capability exception. Final closure run: desktop cargo test (lib+bins), control-plane go test ./... + go vet, web 419 tests, agent cargo test --workspace — all exit 0.
- L6 Known accepted/limitations: desktop-only local log folder/file opening has no browser equivalent; desktop schedule form lacks full Tab cycling; channel type labels reuse desktop labels; GPUI visual checks not executed (compile/model tests only).
