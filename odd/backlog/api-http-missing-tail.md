# Backlog: recover the archive-era tail of docs/api/http.md
Status: RESOLVED — verified 2026-12-25 at v0.1.54. No missing archive endpoint was found.

## Resolution
All cold-archive routes registered in `control-plane/internal/api/handler.go` (lines 356-361) and implemented in `archive_settings.go`, `archive_days.go` and `archive_consult.go` are documented in `docs/api/http.md` under [Cold archive settings](../../docs/api/http.md#cold-archive-settings) and [Cold archive days, verification and consult](../../docs/api/http.md#cold-archive-days-verification-and-consult):

- `GET, PUT /api/settings/archive` and `GET /api/settings/archive/public-key`
- `GET /api/archive/days` and `POST /api/archive/days/{day}/verify`
- `POST /api/archive/consult`, `GET /api/archive/consult/{session}/events` and `DELETE /api/archive/consult/{session}`

The dropped tail therefore contained no distinct archive endpoint that still needs recovery; the history below is kept for reference.

## What happened
Commit 30c81f0 (pre-v0.1.43) wrote `docs/api/http.md` already truncated by a tool output cap: the file ended at line 759 of an 804-line source with the stray artifact marker `[Showing lines 1-759 of 804 (50.0KB limit). Use offset=760 to continue.]` as its last line. The truncated file was restored as-is when the API docs were brought back, so the marker was still present.

In 0.1.50 the stray marker line was removed, but that only cleans the artifact: the content behind it was never recovered.

## What may still be missing
- Roughly 45 lines of archive-era HTTP API documentation (the original source ended at line 804; the shipped file held 759).
- The surviving sections are current and match the shipped API, so the gap is limited to material that was in the dropped tail — most likely cold-archive endpoints and their parameters/response shapes.

Checked at resolution: all archive routes, parameters and status codes listed above are present in `docs/api/http.md`, so no missing archive endpoint or contract remains.

## How to recover (when scheduled)
Reconstruct the section from sources of truth rather than guessing:
- `docs/features/storage-and-retention.md` for the archive model and semantics.
- The current archive API routes in `controld` (handlers and route table) for paths, methods, query parameters, and status codes.
- The archive route tests for exact request/response examples and error messages.

Add only what the routes and tests actually implement, and keep the existing conventions of the file (JSON envelope, method-error descriptions, `file.go:line` references).
