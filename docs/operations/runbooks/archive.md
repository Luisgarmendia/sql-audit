---
title: Runbook - manage and verify the cold archive
owner: TBD
sources:
  - control-plane/internal/api/archive_days.go
  - control-plane/internal/api/archive_consult.go
  - control-plane/internal/archive/consult.go
  - control-plane/cmd/controld/verify_archive.go
verified: db5df24
status: current
---

# Manage and verify the cold archive

How archived days are produced is in [Storage and retention § Cold archive](../../features/storage-and-retention/README.md#cold-archive);
endpoints are in the [HTTP API](../../api/http.md#cold-archive-days-verification-and-consult). All endpoints need an admin token.

## List and re-verify

- `GET /api/archive/days` shows every archived day and late segment, newest first, with status and `verified_at`.
- `POST /api/archive/days/<YYYY-MM-DD>/verify` re-checks the day file and its late segments and returns one result per file.
  A failure marks the unit `failed` with the reason; nothing is deleted from SQLite because of it.

## Consult archived events

1. `POST /api/archive/consult` with `{"from_day": "2026-03-01", "to_day": "2026-03-07"}` (at most 31 days). Files are verified first;
   if any fails the request is refused (422) and nothing is loaded.
2. Query `GET /api/archive/consult/<session>/events?principal=...&q=...` (same filters and paging as `/api/events`, including
   `grouped=1` with the same grouped contract). Responses carry `"archived": true` and `X-Archived-Data: true`.
3. `DELETE /api/archive/consult/<session>` when done. At most 3 sessions exist at once; each expires 30 minutes after its last use and
   a background task expires them every minute, they are dropped when controld stops, and any leftover is removed when it starts. The temporary databases live in `<data-dir>/archive-consult/` and count toward disk use while open.

## Verify offline (external auditor)

Copy the archive folder and export the public key (`GET /api/settings/archive/public-key`, saved as `archive-public.pem`), then on any
host with the `controld` binary (no database or data directory needed):

```
controld verify-archive D:\archive-copy --public-key archive-public.pem
```

It prints `OK` or `FAIL` per file set (day, segment, rows, SHA-256, key id) and a summary, and exits with status 1 when any manifest
signature, key id, hash or row count does not verify, when a data or signature file has no manifest, or when no manifest is found.

## Recover a failed day

A day is `failed` when its files are missing or corrupt. Its events stay in SQLite, so nothing is lost while you repair it.

1. Copy the three files of the day (`<YYYY>/<day>.jsonl.gz`, `.manifest.json`, `.manifest.sig`; late segments as `<day>.late-<n>.*`) back from a copy of the share
   to the same folder.
2. Run `POST /api/archive/days/<day>/verify`. On success the day becomes `verified` and the next retention run finishes removing its events.
3. If it still fails, read the `error` (`manifest signature is invalid` = wrong or altered copy or another signing key; keep the original
   `archive-signing.key.enc` and master key, see [backup and restore](backup-and-restore.md)).
