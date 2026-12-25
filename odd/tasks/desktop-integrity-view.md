# Desktop integrity view and sealing

Feature: manage audit integrity from the desktop app (view seals, verify, seal) instead of PowerShell/API.
Base: origin/main `fc11086` (v0.1.53) + pending fixes. Follow-up to dashboard attention warnings.

## Specs

- **S1 — User request (verbatim):** «pero eso debeo de poder hacerlo desde el app no desde la consola» (about sealing missing integrity hours shown by the dashboard) and «bueno dale ya queda con trabajo para la siguiente».
- **S2 — New desktop view «Integridad»:**
  - Add `View::Integridad` to the desktop sidebar/view model (`desktop/src/app.rs` View enum/ALL/index/label/state slots selected+scroll array sizes, render dispatch, key hints, status bar; `desktop/src/app/sidebar.rs` view icon) placed so existing numeric shortcuts 1–9 stay unchanged (append after the ninth view / no digit shortcut). Implement as a module `desktop/src/app/integrity_view.rs` following `reports_view.rs`/`noise_view.rs` patterns (pure model + state + render + tests).
  - Instance selector inside the view listing known instances (from snapshot/agents data already loaded; preselect the instance passed from the attention item or the first known instance; keep selection across refresh). If no instance exists show empty state.
  - Data displayed for the selected instance: seals list from `GET /api/integrity/seals?instance_id=<id>` (period start/end shown in local display zone, event count, short hash; empty message), summary count + last seal, and closed-hours-without-seal count for the instance from the dashboard attention data when available (label "Horas cerradas sin sello"; 0 when none). Optional reconciliation section (`GET /api/integrity/reconciliation?instance_id=`) mirroring the web panel rows/summary if it fits the layout.
  - Actions:
    - **Sellar ahora** (admin only): `POST /api/integrity/seal` JSON `{"instance_id":"<selected id>"}`; shows busy state, then success message with `created` count (e.g. «Periodos sellados: N.») and refreshes seals + dashboard/attention; errors shown inline (never panic). Viewer role (`can_mutate()` false) sees action gated/disabled with the existing admin hint (`deny_viewer` / gated_button pattern), verify/list remain available. Call again allowed for idempotent 0.
    - **Verificar**: `GET /api/integrity/verify?instance_id=<id>&from=&to=` over the selected instance's seal range (min period_start..max period_end) when seals exist, else last 24h from current time (same logic as web `web/src/lib/integrity.js`); shows valid/checked or mismatch periods with Spanish reason text (`event_count_mismatch`, `hash_mismatch`, `prev_hash_mismatch`), busy and error states.
    - Refresh load on entering the view, after sealing, and via the view's refresh action consistent with existing views.
  - Keyboard: the view works with existing sidebar/navigation and panel patterns; primary actions accessible via visible buttons with existing focus/key conventions where other desktop views offer them.
- **S3 — Attention navigation:** integrity attention items (`integrity_missing_hours`, `integrity_invalid`) become actionable: `AttentionAction::Integrity { instance_id }` label «Abrir Integridad ›»; activating (click, Enter/Space in DashboardPane::Attention) sets view to `View::Integridad` preselecting that instance and triggers load. Update the existing test that expected `None` for integrity items. Other attention kinds unchanged.
- **S4 — API client (`desktop/src/api.rs`):** add structs/parsers and calls for seals list, seal POST, verify GET, and reconciliation GET if implemented, following existing auth/error handling (`send_request`/`send_action`/`parse_*`, 401 unauthorized, 403 → viewer hint). Exact contracts: seals 200 array `{id,instance_id,period_start,period_end,event_count,prev_hash,hash,created_at}`; seal 200 `{created}`; verify 200 `{valid,checked,mismatches:[{period_start,period_end,reason}]}`; reconciliation 200 `{instance_id,started_at,rows:[{file_name,delivered,stored,difference}],summary:{files,delivered,stored,ok}}`. No new dependencies.
- **S5 — Tests & docs:** pure tests + in-process HTTP parsing tests (existing `api.rs` serve patterns) + view render/state/action tests (seal success/error, viewer gating, verify valid/mismatch, empty instance, attention navigation) using inline test modules; update sidebar icon test, view shortcut exhaustive test, key-hint tests. Update documentation statements that the desktop lacks integrity controls: `docs/operations/audit-integrity.md` (seal/verify also available in the desktop app's Integridad view, admin required for Sellar), `docs/features/agents/README.md` where the desktop/Integridad gap is stated (if present), and `docs/features/audit-log/README.md` only if it states desktop lacks it. Targeted edits only; never write docs from truncated reads. Web stays as is (already has IntegrityPanel).
- **S6 — Verification:** full `cargo test` + `cargo build`; no changes to control-plane sealing logic/auth; UI viewer gating is convenience only (server enforces admin for POST seal).

## Tasks

- T1 (Desktop writer — S2–S6): API client + Integrity view + attention action/navigation + sidebar/view registration + tests + targeted docs. Route: writer. Commit after verification.
- T2 (Parent — S6): independent check, commit slices, **include in next version (v0.1.54) together with desktop-reopen-after-update and dashboard open-hour integrity fix**; publish when ready.

## Log

- L1: User: «pero eso debeo de poder hacerlo desde el app no desde la consola»
- L2: User: «bueno dale ya queda con trabajo para la siguiente»
- L3: Exploration facts: desktop View enum currently 11 views (Dashboard, Audit, Instances, Databases, Agents, Alarms, Noise, Settings, Logs, Reports, Timeline); state arrays selected/scroll sized 12; sidebar icon map requires icon per view; attention `AttentionAction` at app.rs:10791 maps agent→Agents, delivery→Settings, integrity currently None (test app.rs:15032). Web `IntegrityPanel.svelte` does reconciliation, seals list, Sellar ahora (admin via POST /api/integrity/seal {instance_id}), Exportar JSON, Verificar (range from seals else 24h); API contracts in control-plane/internal/api/integrity.go and docs/api/http.md:1352-1400. Desktop patterns: api send_request/send_action/parse_*, can_mutate/deny_viewer/gated_button, reports_view.rs state/async/render.
