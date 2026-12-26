# Web and desktop feature parity

Bring the web console and the desktop console to feature parity in both directions: everything the web does, the desktop does, and everything the desktop does, the web does.

## Specs
- S1 User request (verbatim): "Ok hagamos que todo lo que hace la web lo haga el destop y viseversa"
- S2 Prior comparison (accepted as the starting gap list): web-only features missing in desktop — (a) maintenance windows administration (create/edit/delete), (b) scheduled reports administration (create/edit/delete/download latest), (c) signed evidence package download from the audit log, (d) command palette, (e) manual agent bundle download (desktop already downloads the installer). Desktop-only / partial in web — (f) Integrity as a dedicated first-class view (web currently exposes it only as a panel inside Agents).
- S3 Parity rule: each added feature mirrors the behaviour of its original console: same HTTP API endpoints, same admin/viewer permissions and disabled states, same validations/error surfacing, same destructive confirmations, same data shown. Both consoles stay bilingual ES/EN (Spanish default unchanged, English complete) for all new copy; new UI copy uses the existing i18n tables/pattern with parity tests.
- S4 No regressions: existing behaviour and tests in both consoles stay green; new tests cover the new screens/logic (API builders, validation, state transitions, rendering/units feasible in each UI). Closure suites: desktop `cargo test` (lib + all bins), `go test ./...` where touched, web `node --test` tests, `cargo fmt --check`/clippy on touched crates.
- S5 Docs: update operator/feature docs that describe the parity gap (desktop console docs / docs/features/reports etc. that say the screens are web-only), and mention the new web Integrity view where relevant.

## Tasks
- T1 Desktop maintenance windows admin (Alarms view) — in progress: writer cancelled mid-way by session shutdown, edits kept in tree (maintenance_model.rs/maintenance_view.rs/table maintenance + AlarmPane::Maintenance); compile errors (format.rs test helpers scope, private maintenance_window_body_value) diagnosed and same writer resumed (my3q2sef-1-tont). (S2a, S3, S4)
- T2 Desktop scheduled reports admin (Reports view) — CRUD + download latest mirroring web, ES/EN, tests. (S2b, S3, S4)
- T3 Desktop signed evidence download (Audit view) — range dialog + save file mirroring web EvidenceDialog, ES/EN, tests. (S2c, S3, S4)
- T4 Desktop agent manual bundle download + i18n/tests — done (0d63ca6; lib 358 + bin 326 pass; bundle endpoint/filename/UI prompt ES/EN) (S2e, S3, S4)
- T5 Desktop command palette (Ctrl/Cmd+K) with the web action set, ES/EN, tests. (S2d, S3, S4)
- T6 Web Integrity dedicated view/parity with desktop Integrity view, ES/EN, tests — done (f1b3191; view=integrity nav item, selector/summary/missing-hours/refresh/i-s-v-r shortcuts, entries navigate, export JSON kept, 419 web tests, bundle rebuilt) (S2f, S3, S4)
- T7 Docs update + closure verification. (S5, S4)
- T8 Desktop Integrity export JSON (mirror web export of seals) and align web/desktop Integrity capabilities found by mapping (web: instance selector, missing-hours, seals summary, refresh, shortcuts; desktop: export JSON). (S2f, S3, S4)

## Log
- L1 "Ok hagamos que todo lo que hace la web lo haga el destop y viseversa"
- L2 Gap list from the earlier comparison (table web-vs-desktop): maintenance windows admin, scheduled reports admin, signed evidence download, command palette, manual agent bundle (web-only); Integrity dedicated view (desktop-only; web panel inside Agents).
- L3 Mapping (explorer): web-only features confirmed with contracts; desktop Integrity lacks web export JSON (T8 added); web Integrity lacks desktop selector/missing-hours/summary/refresh/shortcuts (covered T6); web exposes 31+3 palette commands; desktop only local-log-folder setting is impossible in browser. T4 done 0d63ca6; T6 done f1b3191.
- L4 T1 writer my3oz34f cancelled at 45 turns/115 tool calls with partial edits; compile errors: format.rs tests cannot see private tegucigalpa/new_york helpers, maintenance_window_body_value private used by api.rs/maintenance_view; resumed continuation my3q2sef-1-tont to finish and verify.
