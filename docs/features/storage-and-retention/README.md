---
title: Storage and retention
owner: TBD
sources:
  - control-plane/internal/store/**
  - control-plane/internal/backup/**
  - control-plane/internal/api/storage.go
  - control-plane/internal/api/backup_schedule.go
  - control-plane/internal/store/backup_schedule.go
  - control-plane/cmd/controld/*.go
  - control-plane/internal/config/config.go
verified: 6e97d57
status: current
---

# Storage and retention

Storage and retention owns the control plane's embedded SQLite database and the lifecycle around
it: schema migrations, the `settings` key/value table, storage statistics, scheduled pruning of
audit events, and encrypted backup and restore, including scheduled backups with count-based
retention. It is also the layer every other feature stores
through, because `internal/store` is "the embedded (SQLite) storage layer. Only this package issues
SQL" (`control-plane/internal/store/doc.go:1`).

Use cases, one line each:

- Open the database at startup and apply pending migrations before serving.
- Prune audit events older than the retention window on a schedule.
- Report database size and contents, and change the retention window (`GET`/`PATCH /api/storage`).
- Create an encrypted `.sqlbackup` of the database, the CA and the master key (`POST /api/backup`).
- Run encrypted backups automatically on a daily or weekly schedule and keep the newest copies in a destination directory.
- Restore such a backup into a data directory before starting the service (`controld restore-backup`).
- Persist small settings (retention, SMTP, LDAP, backup schedule/state) in one key/value table.

Who uses it:

- **Operators** see storage statistics, change `retention_days`, download backups, configure
  scheduled backups (admin-only) and list or run backups from the console or the HTTP API
  ([HTTP API § Storage and backup](../../api/http.md#storage-and-backup)).
- **Operators on the host** perform the restore with the `controld restore-backup` command
  (`control-plane/cmd/controld/restore.go:314`).
- **Every control-plane subsystem** - ingest, the rules engine, the CA registry, session auth and
  the HTTP API - reads and writes through `store.Store`; agents never open the database, they
  report over gRPC.

## Components (C4 level 3)

The store package and the pieces that drive it:

```mermaid
flowchart TB
    subgraph callers["Callers inside controld"]
        api["HTTP API<br/>api/handler.go, api/storage.go, api/backup_schedule.go"]
        bks["Backup scheduler<br/>cmd/controld/backup_scheduler.go"]
        ingest["Ingest server"]
        rules["Rules engine"]
        ca["CA registry"]
        ret["Retention loop<br/>cmd/controld/retention.go"]
        cli["CLI<br/>issue-agent, restore-backup"]
    end
    subgraph store["internal/store"]
        open["Open / OpenExisting / Close<br/>store.go"]
        migrate["Migration runner<br/>migrate.go"]
        events["Event repository<br/>store.go, query.go"]
        domains["Domain repositories<br/>agents, instances, alarms, certificates,<br/>exclusions, followed, inventory,<br/>sessions, renewal, dashboard"]
        settings["Settings<br/>settings.go, storage.go, ldap.go, backup_schedule.go"]
        snapshot["Storage operations<br/>StorageStats, DeleteEventsBefore,<br/>SnapshotTo, Checkpoint<br/>storage.go"]
        seal["Secret sealing<br/>seal.go"]
    end
    bkp["internal/backup<br/>.sqlbackup crypto"]
    db[("SQLite database<br/>--db-path / CONTROLD_DB_PATH<br/>WAL mode")]
    datadir[("Data directory<br/>--data-dir / CONTROLD_DATA_DIR")]
    archive[("Backup destination<br/>operator-chosen")]

    api --> snapshot
    api --> settings
    api --> bkp
    bks --> api
    ingest --> events
    rules --> domains
    ca --> domains
    ret --> snapshot
    cli --> open
    cli --> bkp
    open --> migrate
    migrate --> db
    events --> db
    domains --> db
    settings --> db
    settings --> seal
    snapshot --> db
    seal --> datadir
    bkp --> archive
```

| Component | Responsibility | Code |
|---|---|---|
| Store handle | Opens the SQLite file with `busy_timeout(15000)`, WAL, `synchronous(NORMAL)` and foreign keys, runs migrations, and checkpoints the WAL on close | `control-plane/internal/store/store.go:59` `Open`, `:74` `OpenExisting`, `:82` `Close`, `:60` DSN |
| Migration runner | Embeds `migrations/*.sql`, sorts them by version, applies each unapplied file in its own transaction and records it in `schema_migrations` | `control-plane/internal/store/migrate.go:24` `loadMigrations`, `:51` `migrate`, `:77` `applyMigration` |
| Event repository | Inserts audit events (single and batched, with dedup) and queries them newest first | `control-plane/internal/store/store.go:113` `InsertBatch`, `control-plane/internal/store/query.go` |
| Domain repositories | Instances, agents, alarms, certificates, exclusions, followed tables, inventory, sessions, renewals and dashboard aggregates | `control-plane/internal/store/*.go` |
| Settings | Key/value rows for retention (`storage.go`), SMTP (`settings.go`), LDAP (`ldap.go`) and backup schedule/state (`backup_schedule.go`) | `control-plane/internal/store/storage.go:92`, `control-plane/internal/store/settings.go:11`, `control-plane/internal/store/ldap.go:12`, `control-plane/internal/store/backup_schedule.go` |
| Storage operations | Statistics (event count, database/WAL bytes, oldest/newest event), batched deletes, `VACUUM INTO` snapshots and WAL checkpoint | `control-plane/internal/store/storage.go:24`, `:138`, `:174`, `:185` |
| Secret sealing | AES-256-GCM under the master key for stored passwords | `control-plane/internal/store/seal.go:30` `SealSecret` |
| Retention loop | First purges notification deliveries older than 30 days (fixed, independent of `retention_days`, also when `retention_days` is 0), then reads `retention_days`, deletes old events in batches, checkpoints and logs | `control-plane/cmd/controld/retention.go:15` `runRetentionOnce`, `:38` `runRetentionLoop` |
| Session purge loop | Deletes expired `auth_sessions` rows every 10 minutes (the session lifecycle belongs to access control) | `control-plane/cmd/controld/sessions.go:11`, `:14` |
| Storage API | `GET`/`PATCH /api/storage`, `POST /api/backup`, `GET`/`PUT /api/backup-schedule`, `GET /api/backups`, `POST /api/backups/run`; backup builds the ZIP on disk in a private staging directory, streams encryption to a temp file and streams the response | `control-plane/internal/api/storage.go:91` `handleStorage`, `:183` `handleBackup`; `control-plane/internal/api/backup_schedule.go:119` `handleBackupSchedule`, `:208` `handleBackups`, `:249` `handleBackupRun` |
| Backup scheduler | Minute loop that runs due scheduled backups in the platform time zone, records the outcome and prunes the destination to `retention_count` platform files | `control-plane/cmd/controld/backup_scheduler.go:102` `runBackupSchedulesOnce`; `control-plane/internal/api/backup_schedule.go:293` `RunBackup`, `:419` `pruneBackups` |
| Backup crypto | `.sqlbackup` format: argon2id key derivation, then AES-256-GCM; version 2 streams 1 MiB authenticated chunks with a final empty chunk (legacy version 1 whole-file format still decrypts) | `control-plane/internal/backup/stream.go:15` `ChunkSize`, `:33` `IsEncryptedFile`, `:51` `EncryptFile`, `:175` `DecryptFile`; `control-plane/internal/backup/crypt.go:114` `Encrypt`, `:147` `Decrypt` |
| Restore command | Streams decrypt of an encrypted backup (v1 or v2) to a removed `0600` temp file, validates a backup (allow-listed entries, manifest sizes and SHA-256) and restores it into a data directory; entries are read into memory to verify, so memory scales with archive contents | `control-plane/cmd/controld/restore.go:332` `restoreBackupCommand`, `:143` `readBackupZip`, `:232` `restoreEntries` |

## External dependencies

| Dependency | Path / default | Used for | Source |
|---|---|---|---|
| SQLite database file | `--db-path` / `CONTROLD_DB_PATH`; `controld.db` for a foreground run, `<data-dir>/controld.db` for `controld service` | All persisted state | `control-plane/internal/config/config.go` `load`; [Deployment](../../architecture/deployment.md) |
| WAL side files | `<db-path>-wal` next to the database, plus the transient `-shm` shared-memory file while it is open | Write-ahead log in WAL mode | `control-plane/internal/store/store.go:60`; `control-plane/internal/store/storage.go:24` `StorageStats` |
| Data directory | `--data-dir` / `CONTROLD_DATA_DIR`; `controld-data` for a foreground run, the platform service directory for `controld service` | CA, certificates, master key, admin token; also holds the temporary `backup-staging-*` directory with the plaintext snapshot, ZIP and manual ciphertext temp file, removed after use/on error | `control-plane/internal/config/config.go` `load`; `control-plane/internal/api/storage.go:316` `BuildBackupArchive` |
| Backup destination | Configured in `backup.schedule` (`PUT /api/backup-schedule`), an absolute existing writable directory; scheduled/run-now backups write version 2 encrypted `.sqlbackup` files there via a `0600` temp file (removed on failure), while `POST /api/backup` streams the archive to the HTTP client and keeps nothing in the destination | Automatic restore points, pruned by `retention_count` (1..50, default 7) on platform-named files only; limits are disk space and filesystem, not memory | `control-plane/internal/api/backup_schedule.go:293` `RunBackup`, `:363` `writeBackupAtomic`; `control-plane/internal/store/backup_schedule.go` |

The SQLite driver is `modernc.org/sqlite`, a pure Go, cgo-free implementation
(`control-plane/internal/store/store.go:12`). The database file itself is not encrypted; individual
secrets are sealed with the master key ([Data classification](../../security/data-classification.md)).

## Depends on / used by

- **Uses:** the SQLite driver, embedded migration files, the master key and data directory
  (`config.MasterKey`, `config.ReadMasterKeyFile`), and `golang.org/x/crypto/argon2` for backup
  encryption (`control-plane/internal/backup/crypt.go:29`).
- **Used by:** the ingest server, the HTTP API, the rules engine, the CA registry, session auth,
  the retention, session-purge and backup-scheduler loops, `controld issue-agent` and
  `controld restore-backup`.

## See also

[Data](data.md) · [Flows](flows.md) · [Deployment](../../architecture/deployment.md) ·
[Configuration](../../operations/config.md) · [Data classification](../../security/data-classification.md) ·
[HTTP API § Storage and backup](../../api/http.md#storage-and-backup)

There is no `states.md`: migrations are applied once and never rolled back (the runner has no down
path, `control-plane/internal/store/migrate.go`), and backup files have no stored lifecycle state
(the schedule keeps only the last run outcome in `backup.state`).

## Open questions

- Who owns this feature document? `TBD (owner: project maintainer)`.
- Retention of the configured backup destination is count-based only (`retention_count`); whether
  an age-based policy or off-host copies are required: `TBD (owner: operations)`; the same issue
  is open in [Data classification](../../security/data-classification.md#open-questions).

## Full-text search index

Migration `0022_events_fts.sql` adds `audit_events_fts`, an external-content FTS5 index over
`audit_events` (`principal`, `action`, `client_host`, `object_name`, `database_name`,
`application_name`, `statement`; `unicode61` tokenizer, case-insensitive, diacritics kept). The
document id is the implicit `rowid` of `audit_events` (its primary key is the TEXT `id`). Insert,
delete and update triggers keep it in sync, so retention deletes remove index entries too. The
migration only creates the table, the triggers and three settings; it never indexes existing rows.

- **Availability.** At startup controld probes the embedded SQLite build for FTS5
  (`store.ProbeFTS5`). `modernc.org/sqlite` v1.64.0 supports it. If a build ever does not, the
  migration is skipped, controld logs one warning, sets `search.fts_state` to `unavailable` and the
  events search keeps using `LIKE`.
- **Background build.** Rows that existed when the migration ran are indexed by controld in
  transactions of 2000 rowids with a 50 ms pause between them, so ingest is never blocked for long.
  Progress is stored in `settings`: `search.fts_state` (`building`, `ready`, `unavailable`),
  `search.fts_built_upto` (last indexed rowid) and `search.fts_build_target` (highest rowid at
  migration time). It resumes after a restart. A row is indexed iff `rowid <= built_upto` or
  `rowid > build_target` (the triggers apply the same test), so the index never receives a delete
  for a row it does not hold. New databases start `ready`.
- **Visibility.** `GET /api/storage` adds `search_index_state` and `search_index_percent`.
- **Search semantics.** When the state is `ready` and `q` contains only letters, digits and
  spaces, `q` is matched as tokens: each word is a case-insensitive prefix (`ali` finds `alice`),
  words are ANDed, and only the six columns `q` always searched are matched (`statement` is indexed
  but not searched by `q`). It does not match in the middle of a word (`lic` no longer finds
  `alice`). Queries with any other character (`dbo.ord`, `10.0.0.`, `%`, `\`) and every query while
  the index is `building` or `unavailable` use the previous case-insensitive substring `LIKE`
  search. User input is never passed as FTS syntax: words are split out, quoted and starred.
- **Caveat.** The index is keyed by `rowid`; `VACUUM` may renumber rowids of tables without an
  integer primary key. controld never runs an in-place `VACUUM`; if one is run by hand, rebuild
  with `INSERT INTO audit_events_fts(audit_events_fts) VALUES('rebuild')`.
- **Restore and consistency.** Backups are made with `VACUUM INTO`, which may renumber `rowid`s and
  so invalidate the index. `controld restore-backup` therefore resets the restored database's index
  (clears it, `built_upto` 0, `build_target` = max rowid, state `building`) so controld rebuilds it
  at next start. At every start controld also runs a cheap check (indexed document count equals the
  number of covered rows, and the lowest and highest 10 covered rows are found in the index under
  their own rowid); on a mismatch it logs `search index inconsistent` and does the same reset.
  Searches use `LIKE` until the rebuild finishes.
- **Statement search.** `statement` is indexed so statement text can be searched by words:
  `GET /api/events?statement_q=drop table` (additive; the existing `statement` filter stays an exact
  case-insensitive match). Same rules as `q`: word-prefix, ANDed, restricted to the statement column
  via FTS5 when the index is `ready` and the text has only letters, digits and spaces; otherwise a
  case-insensitive substring `LIKE`.
- **Locking.** The database is opened with `_txlock=immediate`: every transaction takes the write
  lock at `BEGIN`, so a transaction that already read can never fail with `SQLITE_BUSY` on upgrade
  (ingest, the index builder and reset all rely on it; waiting is bounded by `busy_timeout`, 15 s).
  If the builder still gets busy/locked it retries with exponential backoff (100 ms up to 5 s)
  instead of stopping.
- **Availability reconciliation.** At open: without FTS5 the four `audit_events_fts_*` triggers are
  dropped (inserts must not fail with `no such module`) and the state is `unavailable`. With FTS5
  and a state of `unavailable`, or missing triggers, the triggers are recreated and the index is
  reset to `building`, in one transaction.
- **Ingest cost.** Maintaining the index by trigger makes event inserts measurably slower: a
  verifier measured about 6x slower inserts with all seven columns (including `statement`) indexed.
  The cost is the price of fast search and of statement search; the builder and the triggers never
  hold the write lock for more than one short transaction.

## Evidence packages and scheduled report files

Signed evidence packages (`GET /api/evidence`) reuse the cold-archive Ed25519
signing key (`<data-dir>/archive-signing.key.enc`) and the same exported public
key (`GET /api/settings/archive/public-key`). Each package is a ZIP with
`events.jsonl`, an optional `incident.json`, `manifest.json` and `manifest.sig`;
verify offline with `controld verify-evidence <package.zip> --public-key <pem>`.
The package is stored where the operator downloads it, not in the database. See
the [evidence runbook](../../operations/evidence-package.md).

Scheduled reports write their generated CSV/PDF files under
`<data-dir>/report-runs/<schedule-id>/` (newest 5 kept per schedule, pruned by
the scheduler). Like the archive key and consult databases, this folder lives
under the data directory included in backups and must be writable by the
`controld` service account. Notification attempts for scheduled reports use
`source = report` in `notification_deliveries` (migration
`0042_evidence_reports_maintenance.sql`). The admin screens for evidence,
scheduled reports and maintenance windows are in both the web and desktop
consoles: signed evidence packages download from the audit log or incident
detail, scheduled reports from Reports, and maintenance windows from Alarms.

## Scheduled backups

`controld` can take encrypted backups automatically. The settings live in `settings`:
`backup.schedule` (`enabled`, `cadence` daily|weekly, `weekday` `0`=Sunday..`6`=Saturday or null,
`time_of_day` `HH:MM`, `destination` absolute existing writable directory, `retention_count`
1..50 default 7) and `backup.state` (`last_run_at`, `last_status`, `last_error`, `last_file`).
The passphrase comes only from `CONTROLD_BACKUP_PASSPHRASE` and is never stored, returned or
logged; the API reports `passphrase_configured`. Admin-only routes `GET`/`PUT
/api/backup-schedule`, `GET /api/backups` and `POST /api/backups/run` back the web **Settings →
Backups** and desktop **Copia de seguridad** sections ([HTTP API § Storage and backup](../../api/http.md#storage-and-backup)).

- **Scheduler.** `cmd/controld/backup_scheduler.go` ticks every minute in the platform time
  zone and uses the same local wall-clock rules as scheduled reports: once per local date
  after `time_of_day`, weekly only on `weekday`, DST gap/repeat mirror reports, and a missed
  period runs once later that local date. Failures record `last_status=error`/`last_error` (up
  to 500 characters) and keep `last_file`; the ticker continues and the next period retries.
  Manual run-now and scheduled runs share one process-wide lock.
- **Files and retention.** A successful run calls the shared `BuildBackupArchive` +
  `backup.EncryptFile` path: the plaintext ZIP is built in the data-directory
  `backup-staging-*` directory (removed afterwards and on errors) and encrypted in streaming
  format version 2 (1 MiB chunks) directly into a `0600` temp file in the destination, which
  is fsynced and renamed to `sqlaudit-backup-YYYYMMDD-HHMMSS.sqlbackup` (UTC name); the temp
  file is removed on failure. Then it deletes older platform files so the newest
  `retention_count` remain. Only regular files matching
  `^sqlaudit-backup-\d{8}-\d{6}\.sqlbackup$` are counted or pruned; other files and folders
  are never touched. Retention is count-based only, with no age-based policy or archive
  retention. There is no in-memory size cap. `POST /api/backup` (download) uses the same
  builder and v2 encryption and streams the result from a temp file to the caller.
- **Restore.** Scheduled files use the same encrypted format and restore with
  `controld restore-backup` and the same passphrase (`CONTROLD_BACKUP_PASSPHRASE` or
  `--passphrase-file`); see the [runbook](../../operations/runbooks/backup-and-restore.md).
  Version 2 files need `controld` 0.1.65 or newer; legacy version 1 `.sqlbackup` and plain
  `.zip` backups still restore. Decryption streams to a removed temp file, but the command
  then reads the extracted ZIP entries into memory to verify sizes and SHA-256, so restoring
  a very large archive needs RAM proportional to its contents.

## Cold archive

Instead of deleting days that leave the hot window, controld can write them to a signed archive.
Settings: `archive.enabled` and `archive.destination` (a local absolute folder or a UNC share),
set with `PUT /api/settings/archive` ([HTTP API § Cold archive settings](../../api/http.md#cold-archive-settings)).

- **Hot days (días en caliente).** `retention_days` (`PATCH /api/storage`, integer `0`-`3650`,
  default `90`, `0` keeps everything). With archiving disabled the retention job deletes events older
  than now minus that many days, as before. With archiving enabled it never deletes an unarchived
  event: only **whole UTC days** that end at or before the start of the cutoff day are archived and
  removed, so the day that contains the cutoff instant leaves SQLite once it is complete.
- **Layout.** For each day: `<dest>/<YYYY>/<YYYY-MM-DD>.jsonl.gz` (gzip, one JSON object per event,
  fixed field order: `id, occurred_at, received_at, instance_id, database_name, engine, category,
  action, principal, client_host, object_name, success, severity, session_id, sequence_no, raw,
  application_name, statement`; absent values are `null`), `<YYYY-MM-DD>.manifest.json` (`day,
  row_count, first_event_id, last_event_id, sha256` of the `.gz`, `created_at, controld_version,
  key_id`) and `<YYYY-MM-DD>.manifest.sig` (detached Ed25519 signature over the exact manifest
  bytes). The first/last id are in time order.
- **Job.** Each hourly run, oldest day first: stream the day from SQLite row by row (bounded
  memory) into `*.tmp` files, re-read the `.gz` (SHA-256 and row count), rename the files into place
  (signature last), verify the final files again (signature, key id, hash, rows) and compare the row
  count with the database. Only then record the day as `verified` in `archived_days` and delete its
  exactly the events whose ids are listed in the verified file, in batches of 5000 and only within that UTC day (never by rowid: rowids are reused after deletes). The FTS triggers remove the index entries; then the day is marked `archived`.
  A day already `verified`/`archived` is never exported again. A `verified` day left by a crash is
  verified again from its files (signature, hash, rows, and the hash recorded in `archived_days`) and
  only then finished. If the files are missing or invalid nothing is deleted and the day is marked
  `failed`; it is not re-exported from a partly deleted table, and each run checks it again so it
  completes once the files are restored.
- **Failure.** Any error (unreachable or unwritable folder, corrupted write, mismatch) deletes
  nothing for that day, records `status = failed` with a reason of at most 500 bytes, logs
  `archive: day failed, nothing deleted` with the cause and stops the run; the next run retries the
  day, overwriting only its temporary and previous partial files.
- **Late events.** Events that arrive after their day was archived (for example buffered by an
  agent) are archived by the next run in a supplemental segment `<YYYY>/<YYYY-MM-DD>.late-<n>.jsonl.gz`
  with its own `.late-<n>.manifest.json` (`segment` = n) and `.late-<n>.manifest.sig`, verified the
  same way, recorded in `archived_segments` and then deleted by id. The day file is never rewritten.
  `GET /api/storage` reports `archive_late_rows`, the events still waiting for that.
- **Signing key.** An Ed25519 key generated once at first start in `<data-dir>/archive-signing.key.enc`
  (seed sealed with the master key, mode `0600`, written to a temporary file, fsynced and linked into
  place so a crash never leaves a partial key and an existing key is never overwritten), included in backups (optional entry: restoring an
  older backup without it generates a new key at next start, which cannot verify days signed by the
  lost one; `controld restore-backup` prints a warning in that case). An unreadable key does not stop
  controld: it is logged at start, `GET /api/settings/archive` returns `key_error`, enabling archiving fails
  with the cause, and the retention job keeps deleting nothing. The public key is exported with `GET /api/settings/archive/public-key`.
- **Verify by hand.** Check `sha256sum <day>.jsonl.gz` equals the manifest `sha256`, and
  verify `<day>.manifest.sig` over `<day>.manifest.json` with the exported public key (Ed25519,
  for example `openssl pkeyutl -verify -pubin -inkey pub.pem -rawin -in <day>.manifest.json -sigfile
  <day>.manifest.sig`).
- **List, verify and consult (admin).** `GET /api/archive/days` lists archived days and late segments with
  rows, bytes, status (`verified`, `archived`, `failed` + reason), `verified_at` and path. `POST
  /api/archive/days/{day}/verify` re-checks the day and its late segments (signature, key id, hash, row count and the
  recorded hash) and updates `verified_at`/`status`. `POST /api/archive/consult` loads up to 31 verified days into a
  temporary SQLite database under `<data-dir>/archive-consult/` (at most 3 sessions, 1,000,000 events, 30 minutes idle,
  expired every minute, dropped at shutdown and removed at startup) and `GET /api/archive/consult/{session}/events` answers like `/api/events`, labelled as archived
  data, including grouped parity with `grouped=1`; `q` is a substring search without the index. Nothing unverifiable is ever loaded. See [HTTP API](../../api/http.md#cold-archive-days-verification-and-consult).
- **Offline verification.** `controld verify-archive <dir> --public-key <pem>` verifies every manifest, signature, hash and row
  count under a copy of the archive without the database and exits non-zero on any failure or orphan file
  ([runbook](../../operations/runbooks/archive.md)).
- **Recovering a failed day.** A day whose files are missing or corrupt stays `failed` with its rows kept in SQLite. Restore its
  files (`.jsonl.gz`, `.manifest.json`, `.manifest.sig`) from a copy of the share into the same folder and run
  `POST /api/archive/days/{day}/verify` (or wait for the next retention run, which re-checks it): it returns to
  `verified` and the job finishes removing the exported events.
- **SMB permissions.** The archive folder is written by the account the controld service runs as
  (on a network share a `LocalSystem` service authenticates as the *computer account* `DOMAIN\HOST$`). Grant that account **Modify** on the share **and** the NTFS folder (create files,
  rename, delete); `Settings → Archivo` runs the write/read/delete probe and reports
  `the service account cannot write to ...` when it lacks that. Mapped drive letters are not visible
  to a service: use a UNC path. The folder must exist; controld creates only the `YYYY` sub-folders.
- **Not encrypted.** Archive files are plain gzip (integrity, not confidentiality): protect the
  folder with share permissions ([Data classification](../../security/data-classification.md)).
