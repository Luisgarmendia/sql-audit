# Backlog: recover the archive-era tail of docs/api/http.md
Status: BACKLOG — not scheduled. Documentation completeness only; no code or API behaviour depends on it.

## What happened
Commit 30c81f0 (pre-v0.1.43) wrote `docs/api/http.md` already truncated by a tool output cap: the file ended at line 759 of an 804-line source with the stray artifact marker `[Showing lines 1-759 of 804 (50.0KB limit). Use offset=760 to continue.]` as its last line. The truncated file was restored as-is when the API docs were brought back, so the marker was still present.

In 0.1.50 the stray marker line was removed, but that only cleans the artifact: the content behind it was never recovered.

## What may still be missing
- Roughly 45 lines of archive-era HTTP API documentation (the original source ended at line 804; the shipped file held 759).
- The surviving sections are current and match the shipped API, so the gap is limited to material that was in the dropped tail — most likely cold-archive endpoints and their parameters/response shapes.

## How to recover (when scheduled)
Reconstruct the section from sources of truth rather than guessing:
- `docs/features/storage-and-retention.md` for the archive model and semantics.
- The current archive API routes in `controld` (handlers and route table) for paths, methods, query parameters, and status codes.
- The archive route tests for exact request/response examples and error messages.

Add only what the routes and tests actually implement, and keep the existing conventions of the file (JSON envelope, method-error descriptions, `file.go:line` references).
