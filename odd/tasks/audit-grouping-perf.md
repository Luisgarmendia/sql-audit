# Audit grouped query performance hotfix (v0.1.69)

## Specs
- S1 Live report (desktop.log on Windows host, service running pid 34968, 127.0.0.1:8080 returns 401 to curl /api/version in 4ms): desktop repeats every ~15s `ERROR API GET /api/events?grouped=1&limit=200&offset=0 -> sin conexión: El plano de control no está accesible en http://127.0.0.1:8080 — en este host inicia el servicio: sc start SqlAuditPlatformControl` while the control plane is up. DB is >1 GiB.
- S2 Root cause (exploration):
  - Desktop `fetch_audit_events` uses a 3s timeout (`desktop/src/api.rs:4408`, `tls.agent(Duration::from_secs(3))`); `Filters::default()` has `grouped: true` and `RangePreset::All` so request is `?grouped=1&limit=200&offset=0` with no time filter; `Err(_)` maps every transport error incl. timeout to generic `unreachable_message(base)` (`api.rs:4643-4664`, second at `:4066`), hiding the real error.
  - Backend `store.QueryEventGroups` (`store/event_groups.go:79-206`) scans **all matching events with raw columns** (`allEventsForWhere`, no LIMIT), sorts O(N log N), JSON-parses raw repeatedly, runs per-250-event OR queries with `json_extract`, loads batch context `loadBatchEventsFor` (oldest 2000 batches from oldest matched event, `link.go:425-475`), and `annotateGroupedQueryResults` builds batch catalogs again. `limit/offset` only slice groups after full build; OFFSET repeats scan. On a >1 GiB events DB this exceeds 3s → timeout reported as "sin conexión". Flat mode is bounded indexed LIMIT and stays fast.
- S3 Backend hotfix: grouped listing must be bounded/read-efficient and return quickly on large DBs:
  - Replace full-table scan with a bounded **recent window** scan sized to collect `offset+limit` groups (e.g. scan cap `clamp(max(5000, (offset+limit)*4), 20000)` events, newest first) including necessary lookback/batch context for the window; avoid re-loading batch catalogs twice (compute once and reuse for link annotation/query results); cache parsed raw per event and avoid JSON parsing in sort comparators; early-skip split-part checks for events with no split indicators; remove `id` tiebreaker mismatch or add matching index.
  - New migration `0049_grouped_perf.sql` with indexes helping window/split lookups (e.g. `CREATE INDEX IF NOT EXISTS idx_audit_events_occurred_seq_id ON audit_events (occurred_at DESC, sequence_no DESC, id DESC);` and `idx_audit_events_instance_occurred_session ON audit_events (instance_id, occurred_at, session_id);` — verify names/columns against schema/tests).
  - Preserve all existing grouped API semantics for normal-sized data: group fields, children order/cap, split collapse, link rules, flat mode unchanged, tests green. When the scan window is hit before exhausting matches, return the newest groups that fit with `total = offset + len(groups)` (no false next pages) and additive top-level `scan_capped: true`; otherwise `scan_capped: false` and exact `total` as today. Document behavior and add tests proving bounded scan (cannot load all rows), capped response fields/pagination/no duplicate/missing within scanned window, and normal small-DB exactness.
  - `GET /api/events/{id}` detail/archive consult sharing helpers must remain correct; archive consult grouped path gets same bounded behavior if sharing QueryEventGroups.
- S4 Desktop hotfix: audit list read timeout raised to 20s (`AUDIT_READ_TIMEOUT` or equivalent; apply to `fetch_audit_events` and flat `fetch_events`, not unrelated calls); transport errors log the actual ureq error text and distinguish timeout vs connection failure in user message (e.g. timeout: "El plano de control no respondió a tiempo en <base>" vs unreachable connection message; preserve i18n ES/EN); parse additive `scan_capped` on grouped response and show a localized notice when true (equivalently web); keep 401/HTTP error behavior unchanged. Tests for timeout classification/messages, timeout applied, `scan_capped` parsing, notice model/i18n parity.
- S5 Web hotfix: parse additive `scan_capped` on grouped `GET /api/events` response and show a localized ES/EN notice in audit list when true ("Se agruparon los eventos más recientes; afiná los filtros o usá Vista plana" / EN equivalent), no breakage when absent; tests + i18n parity.
- S6 Release: docs/changelog v0.1.69, bundle, closure suites, publish. Migration auto-applies on server update.

## Tasks
- T1 (S3) Backend bounded grouped scan + migration 0049 + tests; report final contract/fields/perf bounds.
- T2 (S4) Desktop timeout/error classification + scan_capped notice + tests.
- T3 (S5) Web scan_capped notice + tests.
- T4 (S6) Docs, notes/bump 0.1.69, closure suites and publish. Parent owns.

## Log
- L1 Live report S1; root cause S2; scope S3-S6 and tasks T1-T4.
- L2 T3 web 2ccfa2c + bundle 5a1d36c (509 web tests); T2 desktop dc990cc (lib 400/bin 404); T1 backend latest commit (bounded scanCap, migration 0049 indexes, scan_capped top-level grouped response; go test ./... + vet green). Docs/notes/bump pending.

- L3 v0.1.69 published: commits 2ccfa2c + 5a1d36c (web notice + bundle), dc990cc (desktop timeout/scan_capped), dcef8be (backend bounded scan + migration 0049), 84c021d (tracking), 8b1c8e6/e206894/1fded8c (notes/bump/docs); ci-linux green on 1fded8c; tag v0.1.69; Release success 14m26s; gh release v0.1.69 9 assets verified.
