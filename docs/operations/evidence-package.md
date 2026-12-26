---
title: Runbook - signed evidence packages and scheduled reports
owner: TBD
sources:
  - control-plane/internal/archive/evidence.go
  - control-plane/internal/api/evidence.go
  - control-plane/cmd/controld/verify_evidence.go
  - control-plane/cmd/controld/report_scheduler.go
  - control-plane/internal/store/report_schedules.go
  - control-plane/internal/store/maintenance_windows.go
  - control-plane/internal/store/migrations/0042_evidence_reports_maintenance.sql
  - docs/images/evidence-package.svg
verified: db5df24
status: current
---

# Signed evidence packages

An evidence package is a ZIP attachment exported from the control plane and
verifiable offline without the database or data directory. It reuses the same
Ed25519 archive signing key as the cold archive (`<data-dir>/archive-signing.key.enc`).

![Signed evidence package — export and offline verification](../images/evidence-package.svg)

Figure — Signed evidence package: export ZIP, manifest, Ed25519 signature and offline verification.

## Export

`GET /api/evidence` (viewer or admin) returns `application/zip`:

- **Incident package:** `?incident_id=<id>` — the incident's related events as
  the incident detail shows them (hidden batch/RPC rows excluded; `rows_over`
  incidents list linked access events), plus `incident.json` with metadata,
  related `event_ids` and `changes` (baseline/config changes included when the
  incident has them). Unknown incident is 404.
- **Range package:** `?from=<RFC3339>&to=<RFC3339>` with optional `instance_id`
  (or `instance`), `principal`, `client_host`, `category`, `action`, `object`,
  `database` and `include_batches=1`. Hidden batch rows are excluded unless
  `include_batches=1`. `from` and `to` are required and `to` must be after
  `from`; invalid filters are 400.

The ZIP contains:

- `events.jsonl` — canonical JSON lines with every stored event column and
  `raw` parsed as a JSON value/object, ordered by `occurred_at` then
  `sequence_no`.
- `incident.json` — incident packages only.
- `manifest.json` — `format` (`sqlaudit-evidence-v1`), `kind`
  (`incident`|`range`), `generated_at`, `event_count`, `first_event_id`,
  `last_event_id`, `events_sha256`, `incident_id` or `filters`, `key_id` and
  `controld_version`.
- `manifest.sig` — raw Ed25519 signature over the exact `manifest.json` bytes.

The endpoint returns 503 when the archive signing key cannot be opened (for
example wrong master key or corrupted key file). In that case restore the
original `archive-signing.key.enc` and master key; never regenerate the key over
an existing file.

## Publish the verification key

Export the archive signing public key from the admin API and store it with your
offline copy of the package:

```
GET /api/settings/archive/public-key
```

Save the PEM body as `archive-public.pem` (PKIX `PUBLIC KEY` block, Ed25519).
The same PEM verifies cold-archive manifests (`controld verify-archive`) and
evidence packages (`controld verify-evidence`).

## Verify offline

On any host with the `controld` binary (no database or data directory needed):

```
controld verify-evidence evidence.zip --public-key archive-public.pem
```

The command checks the ZIP entries, `manifest.json` format, detached Ed25519
signature, `key_id`, `events.jsonl` SHA-256, event count, and first/last event
IDs. On success it prints:

```
evidence ok: N events first=<id> last=<id> sha256=<hex> key=<key_id>
```

and exits 0. Any tampering of `events.jsonl`, `manifest.json` or
`manifest.sig`, a wrong public key, or a missing entry prints `FAIL: <reason>`
and exits non-zero. Verification also rejects unexpected ZIP entries, duplicate
entries and `incident.json` in a range package. Keep the signed package and the public key together in your
evidence archive; the public key alone cannot reveal tampering without the
signature check.

## Scheduled reports and maintenance windows

- Scheduled reports are managed with `GET/POST /api/report-schedules` and
  `PUT/DELETE /api/report-schedules/{id}`. The daemon checks due schedules every
  minute in the platform time zone (daily or weekly at `time_of_day`, at most
  once per period via `last_run_at`).
- Generated files live under `<data-dir>/report-runs/<schedule-id>/` with
  UTC-timestamped names; each schedule keeps the newest 5 files. Download the
  latest with `GET /api/report-schedules/{id}/latest` (viewer).
- Schedules validate selectors on create/update: `preset` uses the report
  preset validator, `principal` uses the report glob validator, `instance_id`
  must reference an existing instance (400 otherwise), and channels must exist.
- Due runs are claimed atomically before generation, so concurrent ticks never
  double-run or duplicate notifications. Due uses local wall-clock and local
  date: a spring-forward gap runs after the local time passes, a fall-back
  repeated hour runs once, and a missed period runs once on the next tick later
  the same local date after its scheduled time.
- Each successful run notifies the configured channels with source `report`
  (visible in `/api/notification-deliveries?source=report`) and a summary
  (Spanish by default, English when `SQLAUDIT_LANG=en`) telling operators to
  download from Informes programados (`Scheduled reports` in English). Failures are recorded
  in `last_status`/`last_run_at` and retried next period without stopping other
  schedules.
- Maintenance windows (`/api/maintenance-windows`) suppress alarm incident
  notifications while active without stopping incident creation, updates or
  event coverage; health notices are unaffected. See
  [HTTP API § Maintenance windows](../api/http.md#maintenance-windows).

The admin screens for these features are in both the web and desktop consoles:
scheduled reports are managed from Reports (desktop **Programados** tab),
maintenance windows from Alarms (desktop **Mantenimiento** pane), and signed
evidence packages download from the audit log or an incident's detail. The HTTP
API remains available for automation, and evidence packages can be verified
offline with the `controld verify-evidence` CLI.
