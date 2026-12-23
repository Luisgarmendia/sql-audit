# Reports hardening
Fix what the end-to-end review of the Informes module found.
Extends `odd/tasks/management-reports.md`; where they differ, this document wins.

## Specs
- **S1 Brute force**: a successful login uses up the failures before it. Fail t0, success t1, success t2 within 5 minutes reports one row, not two. A later fail followed by a success reports again.
- **S2 Safe CSV**: a text cell starting with `=`, `+`, `-`, `@`, tab or CR is prefixed with `'`. Values that are plain numbers or percentages (`-5.9%`) stay unchanged.
- **S3 Visible truncation**: the per-instance breakdown reports its real total and whether it was cut at 100; screens and exports say so. Top lists are labelled "Top 10".
- **S4 Local time**: every report endpoint and the export accept `timezone` (IANA name, default `America/Tegucigalpa`, invalid is 400) and `range=today|7d|30d` as an alternative to `from`/`to` (both together is 400). The server resolves the range: `today` is local midnight to now; `7d`/`30d` are local midnight 6/29 days earlier to now. `from`/`to` keep working unchanged.
- **S5 One zone everywhere**: day and hour buckets, off-hours and the exported dates use that zone, correctly across DST changes. The response states the zone and the resolved bounds.
- **S6 Previous period**: with `range`, the previous period is the same local clock window moved back 1/7/30 days (today 00:00-12:00 against yesterday 00:00-12:00). With `from`/`to` it stays the same length immediately before `from`.
- **S7 PDF for managers**: no "Informe" section repeating the header box (CSV keeps it as metadata); categories, presets, reasons and decision states in Spanish; dates as `2026-12-23 12:09:57` local with the zone stated once in the header; no nanoseconds. API JSON values do not change.
- **S8 Performance**: a principal report does not repeat the same aggregate and can use an index for an exact principal. Case-insensitive matching and `*`/`?` wildcards return the same rows as before. `EXPLAIN QUERY PLAN` evidence.
- **S9 Web**: uses `range` + `timezone`; the zone is visible and editable for all report tabs; displayed bounds are the server's; truncation notice shown.
- **S10 Desktop parity**: same ranges as web, timezone and DBA list fields, decisions subject filter and pagination, Trends exports the same data it shows, risk rows show host and object. Usable at 900x600.

## Tasks
- [x] T1 S1-S6 server calculations and API, CSV safety - worker - commit:
- [x] T2 S7 PDF content (after T1) - worker - commit:
- [x] T3 S8 queries and index migration (after T2) - worker + verifier - commit:
- [x] T4 S9 web (after T1) - worker - commit:
- [x] T5 S10 desktop (after T1) - worker - commit:
- [x] T7 agent log search (see L6) - worker - commit:
- [x] T6 release (v0.1.42)

## Log
- L1 User request: "mira revisa bien el la gestion de repotes y mira que en la web como devuelve un vinario no me descarga el pdf"
- L2 Web download fixed separately in eda0070 (v0.1.41).
- L3 User selected all proposed blocks: "Cálculos y CSV seguro, PDF para gerencia, Rendimiento, Igualar escritorio y web"; time zone: "Hora local configurable (recomendado)" ("Hoy", las tendencias, fuera de horario y el PDF usan una misma zona, por defecto America/Mexico_City).
- L4 Decision (agent): the server resolves named ranges so web and desktop cannot differ; the zone is a per-request parameter like today's `timezone`.
- L5 User correction: "esto hay que ver porque deberia de ser de tegucigalpa". Default zone is America/Tegucigalpa everywhere (server, web, desktop, docs), replacing America/Mexico_City. T1 (7c120a8) shipped the old default; the server constant is corrected in its own commit.
- L6 User (desktop inputs and agent logs): "en destop ponle el diseño de tipo input como el de busqueda, y en los log de los agentes pon un buscador". The log search is T7: one search box on web and desktop, matching message and component, case-insensitive, across all stored logs (server side), combined with the instance and level filters.
