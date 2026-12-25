---
title: Management reports
owner: TBD
sources:
  - control-plane/internal/reports/reports.go
  - control-plane/internal/reports/window.go
  - control-plane/internal/store/report_decisions.go
  - control-plane/internal/store/report_zone.go
  - control-plane/internal/store/migrations/0026_report_decisions.sql
  - control-plane/internal/store/migrations/0027_report_principal_index.sql
  - control-plane/internal/api/reports.go
  - control-plane/internal/api/reports_export.go
  - control-plane/internal/reports/export.go
  - control-plane/internal/reports/spanish.go
  - control-plane/internal/reports/pdf.go
  - control-plane/internal/api/handler.go
  - web/src/lib/ReportsView.svelte
  - desktop/src/app/reports_view.rs
  - docs/images/scheduled-reports-maintenance.svg
verified: db5df24
status: current
---

# Management reports

The "Informes" feature turns the audit trail into per-user and per-instance
management views, prepared risk queries, day/hour trends with a previous-period
comparison, saved decisions on a report subject, and CSV/PDF export. This
document covers the control-plane API and the **Informes** views in the web
console and the desktop console. The scheduled reports admin screen is in the
web console (since 0.1.52); the desktop console has no scheduled-reports screen
in this version.

![Scheduled reports and maintenance windows](../../images/scheduled-reports-maintenance.svg)

Figure — Scheduled reports and maintenance windows: due runs, generated files, notifications and notification suppression while a window is active.

## Endpoints

All report reads require an authenticated session; the read-only `viewer`
role may call every GET. Decisions are written with the `admin` role only.
Exact request and response shapes are in
[HTTP API § Management reports](../../api/http.md#management-reports).

| Method | Path | Purpose |
|---|---|---|
| GET | `/api/reports/principal` | S2 report for one principal (exact or Noise glob) |
| GET | `/api/reports/instance` | S3 report for one instance (or the whole fleet) |
| GET | `/api/reports/risk` | S4 prepared risk query |
| GET | `/api/reports/export` | S7 CSV/PDF export of any report |
| GET, POST | `/api/reports/decisions` | list decisions / save a decision (admin) |
| DELETE | `/api/reports/decisions/{id}` | delete a decision (admin) |
| GET, POST | `/api/report-schedules` | list schedules / create a schedule (admin) |
| PUT, DELETE | `/api/report-schedules/{id}` | update partially / delete a schedule (admin) |
| GET | `/api/report-schedules/{id}/latest` | download the last generated file (viewer) |

Common parameters are `range` (`today`, `7d`, `30d`) or `from` and `to`
(RFC3339 or `YYYY-MM-DD`, at most 366 days), `timezone` (IANA name, default
the platform time zone) and `instance` (optional). Unknown parameters are
rejected with 400.

## Time

One zone per request drives the range presets, day and hour buckets, off-hours
and exported dates. A preset starts at local midnight and ends now, and is
compared with the same local clock window 1, 7 or 30 days earlier. `from`/`to`
keep their meaning (a date-only value is a UTC day) and compare with the same
length immediately before. Zone data is embedded (`time/tzdata`), so Windows
hosts need no Go installation.

The platform time zone applies when a report, export or decisions list names no
`timezone`. An admin sets it (`PUT /api/settings/timezone`, default
`America/Tegucigalpa`; names from `GET /api/timezones`), and a change applies to
the next request without a restart. See `docs/api/http.md`.

## Data

Reports read `audit_events` and `inventory_columns`; decisions live in the
additive `report_decisions` table (migration `0026_report_decisions.sql`):

| Column | Meaning |
|---|---|
| `id` | decision id |
| `scope` | `principal`, `instance` or `risk` |
| `subject` | the principal pattern, instance id, or risk preset |
| `range_from`, `range_to` | optional report window the decision was taken on |
| `status` | `revisado`, `justificado` or `requiere_accion` |
| `comment` | trimmed, at most 2000 characters |
| `author` | the session display name or the admin-token label |
| `created_at` | UTC timestamp |

The latest decision of a subject is embedded as `latest_decision` in its
report. A principal report uses the principal pattern as subject, an instance
report the instance id (`*` when no instance is filtered), and a risk report
the preset name.

## Export

`GET /api/reports/export?kind=principal|instance|risk|trends&format=csv|pdf`
accepts the same filters as the matching report (`trends` uses the instance
filters) and builds the export from the same response the screen shows, so
they never disagree. The response is an attachment named
`<kind>-<from>-<to>.<ext>` (local days with `range`, UTC days with
`from`/`to`):

- **CSV** is UTF-8 with CRLF records and RFC 4180 quoting. Each table starts
  with a `# <section>` line and a header row, sections are separated by a
  blank line, and numbers have no grouping separators. Text a spreadsheet would
  run as a formula is prefixed with `'`. It keeps API values, RFC3339 dates
  and a `# Informe` metadata section.
- **PDF** is generated server-side by a small self-contained writer
  (`internal/reports/pdf.go`, no new dependency): A4 portrait, Helvetica and
  Helvetica-Bold with WinAnsi encoding (accented letters and `€` are kept,
  unsupported runes become `?`, `(`, `)` and `\` are escaped). It is written for
  managers: titles and labels in the resolved language (`Accept-Language`,
  then `SQLAUDIT_LANG`, default Spanish), period, zone and filters in the header
  box, local `2026-12-23 12:09:57` dates, grouped counts, wrapped table cells
  that are never cut, automatic page breaks and `Página N de M` footers
  (English `Page N of M`). The
  exact rules are in the HTTP API reference.

In the web console the save dialog opens on the click, before the report is
requested, with the same `<kind>-<from>-<to>.<ext>` name, so the path can
always be chosen. Browsers without a save dialog (or that refuse to show it)
download the file to their downloads folder. The console confirms which of the
two happened.

## Risk presets

`preset` is required and one of:

| Preset | Match |
|---|---|
| `brute_force_success` | successful login with failed logins for the same principal and client host in the previous 5 minutes and since their last success |
| `off_hours_permission_change` | `permission`/`admin` event outside Mon-Fri 08:00-18:00 in the report zone |
| `ddl_by_non_dba` | DDL by a principal not in the DBA allowlist |
| `first_access_sensitive` | first event of a principal on a table with a sensitivity label in the inventory |
| `xp_cmdshell_use` | action or statement mentioning `xp_cmdshell` |

The DBA allowlist is the optional comma-separated `dba` parameter (default
empty, matched case-insensitively). Risk rows are capped at 500; `total` counts
every match.

## Decisions

`POST /api/reports/decisions` takes
`{"scope", "subject", "status", "comment", "range_from", "range_to"}`.
`range_from`/`range_to` are optional but must be sent together. The author and
`created_at` come from the session and server clock, never the body.

`GET /api/reports/decisions` filters by `scope`, `subject`, `status`, `pending`
(boolean), `limit` and `offset`. `pending=true` keeps only the latest decision
of each subject when it is still `requiere_accion`; it cannot be combined with
`status`. `DELETE /api/reports/decisions/{id}` returns 204 or 404.

## Scheduled reports

A schedule stores `name`, `kind` (`principal`|`instance`|`risk`), optional
`instance_id`, `range` (`24h`|`7d`|`30d`|`all`), `cadence` (`daily`|`weekly`),
`weekday` (`0`=Sunday..`6`=Saturday, required weekly and null daily),
`time_of_day` (`HH:MM` in the platform time zone), `format` (`csv`|`pdf`),
`channel_ids`, `enabled`, and optional selectors `principal` (default `*`) and
`preset` (default `brute_force_success`). Channel ids must reference existing
notification channels; validation errors are 400.

`controld` runs a minute ticker that evaluates each enabled schedule in the
platform time zone and runs it at most once per daily/weekly period using
`last_run_at`. The report is built with the same builders as the export
endpoint (CSV/PDF), saved under
`<data-dir>/report-runs/<schedule-id>/<UTC timestamp>.<ext>`, and only the
newest 5 files are kept. A successful run sends a notification through the
schedule channels with source `report`, subject `Informe programado: <name>` and
a short summary (name, kind, range, generated_at, file name and where to
download). Failures are stored in `last_status`/`last_run_at` and retried next
period; one failing schedule never stops the loop. See
[HTTP API § Scheduled reports](../../api/http.md#scheduled-reports) and the
[evidence runbook](../../operations/evidence-package.md#scheduled-reports-and-maintenance-windows).

The scheduled reports admin screen is in the web console; the desktop app has
no scheduled-reports screen in this version. The HTTP API remains available for
automation and other clients.

## Performance and indexes

The reports aggregate in SQL over `audit_events`. Each aggregate runs once
per report: the period-over-period change reuses the report summary. Risk
presets stream their candidate rows and keep at most 500 in memory. The
decision table has `(scope, subject, created_at)` and `(status, created_at)`
indexes.

An exact principal (no `*` or `?`; `[*]`, `[?]`, `[[]` are literals) is searched
with `idx_audit_events_principal_occurred` on `(lower(principal), occurred_at)`
(migration `0027_report_principal_index.sql`), with or without an instance
filter and without `ANALYZE` statistics:

| Query | Before | After |
|---|---|---|
| exact principal | `SEARCH ... idx_audit_events_occurred (occurred_at>? AND occurred_at<?)` | `SEARCH ... idx_audit_events_principal_occurred (<expr>=? AND occurred_at>? AND occurred_at<?)` |
| exact principal + instance | `SEARCH ... idx_audit_events_instance_occurred (instance_id=? AND occurred_at>? AND occurred_at<?)` | same principal index search |
| wildcard principal | time or instance index | unchanged |

Matching is unchanged: ASCII letters are case-insensitive, other letters are
not, and `%`, `_` and `\` are literal. The `LIKE` predicate still filters; the
index only narrows the rows it sees. `LIKE` stops at a NUL character, so a
stored name such as `bob\0x` also matches `bob`; while such a row exists, the
report for that name scans by time as before.

Measured on a development PC (Windows, temporary database, 627k synthetic
events over 30 days, warm cache, median of 5 store calls; it depends on the
hardware and data, so it says nothing about a given server):

| Measure | Before | After |
|---|---|---|
| principal with 27k events, 1 day | 1.06 s | 0.29-0.30 s |
| same, one instance (9k events) | 0.40 s | 0.23-0.32 s |
| same principal, 30 days (28k events) | 8.8 s | 0.41-0.48 s |
| principal with 92 events, 1 day | 0.56 s | 0.003 s |
| wildcard principal, 1 day | 0.67 s | 0.64 s |
| instance report, 1 day, all instances | 0.58 s | 0.44 s |
| ingest, 50k events in batches of 500 | 2500-2800 events/s | 1950-2250 events/s |
| database size | 624 MiB | 652 MiB |

The index costs roughly 20% of ingest throughput in that measurement and 4.5%
more disk. Building it took about 2-3 s at first start; see
[upgrade](../../operations/deploy-and-rollback.md#first-start-after-an-upgrade-index-build).

Not indexed: wildcard principals and the risk presets.
