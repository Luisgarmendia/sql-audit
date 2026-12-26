---
title: Audit integrity
owner: TBD
sources:
  - control-plane/internal/integrity/integrity.go
  - control-plane/internal/store/integrity.go
  - control-plane/internal/api/integrity.go
  - control-plane/cmd/controld/integrity.go
  - control-plane/internal/store/migrations/0040_audit_resilience.sql
  - web/src/lib/IntegrityPanel.svelte
  - desktop/src/app/integrity_view.rs
  - docs/images/integrity-seals.svg
verified: db5df24
status: current
---

# Audit integrity: seals, reconciliation and coverage health

This guide covers the operating process for integrity seals, reconciliation and
coverage health. API shapes and error messages are in `docs/api/http.md`; field
thresholds are in `docs/features/agents/README.md`.

![Integrity seals, missing hours, reconciliation and verification](../images/integrity-seals.svg)

Figure — Integrity seals: closed UTC hours, the SHA-256 chain, missing-hour detection and verification.

## What seals and the chain prove

A seal covers one closed UTC hour `[period_start, period_end)` of one instance's
stored events. Events are ordered by `sequence_no`; each canonical event hash
is SHA-256 over `id`, `sequence_no`, `received_at`, `occurred_at`, `instance`,
`database` (nullable), `category`, `action`, `principal`, `success` and `raw`.
The seal hash is `SHA-256(prev_hash bytes || concatenated event hashes)` and
`prev_hash` is the previous seal hash for that instance, or 32 zero bytes for
the first seal. Hours with no stored events are skipped and the next seal
chains from the last seal before the gap.

Verification recomputes each sealed hour from stored events and compares
`event_count`, `hash` and chain continuity. It detects events changed
(`hash_mismatch`), added or removed (`event_count_mismatch`), and a broken
chain (`prev_hash_mismatch`) after sealing. Seals live in the same database as
the events, so they are evidence only when anchored off-site: exported seal
files stored outside the control-plane server are the anchor that makes
tampering of both the database and its seal table detectable.

Seals are append-only. Sealing hour 12 after hour 13 already exists (a gap
before the latest seal) is skipped/reported and never breaks the chain; seal
earlier hours beforehand if they matter. Missing hours with events before the
latest seal are not backfilled.

## Automatic sealing

`controld` runs a background job every ~15 minutes (`integritySealInterval`)
that seals missing completed UTC hours for every instance with stored events,
bounded to 24 missing hours per instance per run (`integritySealBatch`). It
never seals the current open hour or future hours; the next run continues with
remaining hours in ascending order. Sealing is serialized process-wide and each
insert re-checks the latest seal in a transaction, so the background job and
concurrent manual requests cannot fork the chain. Check the `controld` log for
`integrity seals created` and errors from `integrity seal job failed`.

## Manual sealing

Use admin credentials and send JSON (`application/json`) to
`POST /api/integrity/seal`:

```json
{"instance_id":"sql-01","from":"2026-05-01T10:00:00Z","to":"2026-05-01T12:00:00Z"}
```

`instance_id`, `from` and `to` are optional (`instance_id` omitted seals every
instance with events; `to` defaults to the current UTC hour start; `from`
defaults to after the latest seal or the beginning). `from` and `to` must be
exact UTC hours with `from < to` and `to` not after the current hour start; the
open hour is never sealed. Invalid input is 400. Success returns
`{"created": n}`; repeating a request is idempotent (`created: 0`). Use it to
seal a known closed range after maintenance or before exporting, including
earlier missing hours before any later seal exists.

From either console, open **Integridad** (desktop sidebar; web `?view=integrity`,
after Reports), choose the instance and use **Sellar ahora** to seal its pending
closed hours (`POST /api/integrity/seal` with `{"instance_id":"<id>"}`). The
action requires an administrator role; the button is disabled with the
administrator hint for viewers, who can still list seals, verify, export and read
reconciliation. The API above remains available for scripts and explicit
`from`/`to` ranges.

## Verifying seals

Verify from the **Integridad** view in either console (both verify the
instance's listed seal range, or the last 24 hours when there are no seals), or
from the API as a viewer:

`GET /api/integrity/verify?instance_id=<id>&from=<RFC3339>&to=<RFC3339>`

`from` and `to` are optional bounds on sealed hours. The response is
`{"valid": bool, "checked": n, "mismatches": [{"period_start",
"period_end", "reason"}]}`. `checked: 0` with `valid: true` means no seal
exists in the range (seal first); it is not proof that events are intact.

If verification fails:

1. Record the mismatches and the first failing hour; do not reseal or delete
   seals to hide the failure.
2. Compare the instance's seal rows with the off-site exported JSON for the same
   periods (`hash`, `prev_hash`, `event_count`). A mismatch between database
   seals and the export points to altered seals; matching seals with a failing
   recomputation point to altered/removed/added events.
3. Preserve evidence (copy the database and current exports), identify whether
   retention, archive restore, a rebuild or an unauthorized change explains it,
   and restore the instance database/events from the last trusted backup or
   cold archive if needed.
4. After an authorized restore, re-run verification and export a fresh baseline.
   Deleting events by retention or rebuilding the database normally breaks
   verification of old seals against exported copies; that is expected evidence
   of a changed history, not a reason to rewrite the chain.

## Exporting seals off-site

Download seals as JSON as a viewer:

`GET /api/integrity/seals?instance_id=<id>&from=<RFC3339>&to=<RFC3339>&format=json`

`format` defaults to and accepts only `json`; `format=json` returns an
attachment named for the instance. Each item contains `id`, `instance_id`,
`period_start`, `period_end`, `event_count`, `prev_hash`, `hash` and
`created_at`. Both consoles offer **Exportar JSON** for the selected instance
(`GET /api/integrity/seals?instance_id=<id>&format=json`). Store the downloaded
file outside the control-plane host (a
separate backup/WORM location or offline vault), for example weekly and after
major maintenance, keeping copies across rotations. Never rely on a copy on the
same server: an attacker who can rewrite the database could also rewrite its
seals. Verify the exported file is readable JSON, keep its date/range metadata,
and retain old exports so tampering of both database and seals remains
detectable. Schedule the download with a viewer token or operator procedure.

## Reading reconciliation

`GET /api/integrity/reconciliation?instance_id=<id>` (viewer; missing
`instance_id` is 400) compares the latest heartbeat's delivered rows per audit
file with stored events: `rows` has `file_name`, `delivered`, `stored` and
`difference` (`stored - delivered`), and `summary` aggregates `files`,
`delivered`, `stored` and `ok` (true when every difference is 0).

Reading the numbers:

- `stored` counts events of the instance whose `raw.file_name` matches the file
  and whose `received_at` is at or after the newest stored agent start
  (`agents.started_at`, reported in the heartbeat). If no start is stored (old
  agent), `started_at` is null and all stored events of the file count, a
  reference independent of server restarts.
- A negative difference (delivered > stored) is normal while events are still
  buffered on the agent or not yet accepted; they appear as extra delivered
  rows until sent. A positive difference (stored > delivered) can come from an
  agent restart (delivered counts reset), events stored before the reported
  start, duplicate/replayed rows, or files omitted by the cap.
- Counts cover only files the agent reports: at most 200 per instance
  (zero-row files omitted), in memory since the agent process started. An old
  agent without `file_progress` shows no rows, not a mismatch.

## Reading coverage risk and degraded exclusions

`GET /api/agents` health reasons include `coverage_at_risk` (warn when the
agent's lag is at least half of the coverage window) and `coverage_exceeded`
(critical when lag reaches the full coverage window, so audit files may already
be rolling over and losing events). The window estimates how long audit data is
retained before SQL Server deletes the oldest file: with retention facts
(`capacity = max_rollover_files * max_file_size_bytes`,
`total_file_bytes > 0`, `elapsed = now - oldest_file_unix_ms > 0`) it is
`capacity * elapsed / total_file_bytes` (average ingest rate); few small files
give days or weeks and full files approach `elapsed`. Missing capacity or
`total_file_bytes` falls back to plain `elapsed`. The message follows the
resolved language (`Accept-Language`, then `SQLAUDIT_LANG`, default Spanish) and
shows hours with one decimal; in Spanish it says `Cobertura estimada de
auditoría: ~10.0 h; el agente está atrasado 6.0 h (...)` when estimated from
the rate, or `Cobertura de auditoría: ...` on the elapsed fallback (English:
`Estimated audit coverage: ...` / `Audit coverage: ...`).

Coverage uses the last known values of the newest active audit path and keeps
evaluating while the agent is offline; an offline agent can show
`agent_offline` together with a coverage reason. A future `newest_event_unix_ms`
is unusable and falls back to `lag_seconds`. On Linux the agent derives the
oldest file time from the audit file name timestamp (a conservative estimate;
coverage appears slightly shorter and warnings may fire early); if no usable
file time exists it reports 0 and no coverage reason is produced. A zero or
future oldest file time, or no newest-event/lag fact, produces no coverage
reason.

`exclusions_degraded` (warn) appears while SQL Server rejects some exclusion
rules and the agent applies fewer: the message is the agent's
`degraded_message` (how many rules apply, the cause and when the full set will
be retried). Rules left out hide nothing; the agent retries the full set after
10 minutes, doubling up to 60 minutes, and clears the warning on success (a rule
change or restart retries immediately). It does not suppress other health
reasons. Old agents that put the text in `last_error_message` still show
critical `read_error`.
