---
title: Management reports
owner: TBD
sources:
  - control-plane/internal/reports/reports.go
  - control-plane/internal/reports/window.go
  - control-plane/internal/store/report_decisions.go
  - control-plane/internal/store/report_zone.go
  - control-plane/internal/store/migrations/0026_report_decisions.sql
  - control-plane/internal/api/reports.go
  - control-plane/internal/api/reports_export.go
  - control-plane/internal/reports/export.go
  - control-plane/internal/reports/spanish.go
  - control-plane/internal/reports/pdf.go
  - control-plane/internal/api/handler.go
verified: working-tree
status: current
---

# Management reports

The "Informes" feature turns the audit trail into per-user and per-instance
management views, prepared risk queries, day/hour trends with a previous-period
comparison, saved decisions on a report subject, and CSV/PDF export. This
document covers the control-plane API (P1 and P2). The web and desktop views
are later tasks.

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

Common parameters are `range` (`today`, `7d`, `30d`) or `from` and `to`
(RFC3339 or `YYYY-MM-DD`, at most 366 days), `timezone` (IANA name, default
`America/Tegucigalpa`) and `instance` (optional). Unknown parameters are
rejected with 400.

## Time

One zone per request drives the range presets, day and hour buckets, off-hours
and exported dates. A preset starts at local midnight and ends now, and is
compared with the same local clock window 1, 7 or 30 days earlier. `from`/`to`
keep their meaning (a date-only value is a UTC day) and compare with the same
length immediately before. Zone data is embedded (`time/tzdata`), so Windows
hosts need no Go installation.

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
  managers: Spanish titles and labels, period, zone and filters in the header
  box, local `2026-12-23 12:09:57` dates, grouped counts, wrapped table cells
  that are never cut, automatic page breaks and `Página N de M` footers. The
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

## Performance and indexes

The reports aggregate in SQL over the existing `audit_events` indexes
(`idx_audit_events_occurred`, `idx_audit_events_instance_occurred`,
`idx_audit_events_category_occurred`, `idx_audit_events_failed`). Risk presets
stream their candidate rows and keep at most 500 in memory. The decision table
has `(scope, subject, created_at)` and `(status, created_at)` indexes.

Indexes worth adding when the data grows: `(principal, occurred_at)` for the
principal report and `(category, instance_id, occurred_at)` for the risk
presets; `first_access_sensitive` benefits from an inventory index on
`(instance_id, database_name, table_name)`.
