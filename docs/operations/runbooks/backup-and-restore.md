---
title: Runbook - back up and restore the control plane
owner: TBD
sources:
  - control-plane/internal/api/storage.go
  - control-plane/internal/api/backup_schedule.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/backup/crypt.go
  - control-plane/internal/backup/stream.go
  - control-plane/internal/store/backup_schedule.go
  - control-plane/cmd/controld/backup_scheduler.go
  - control-plane/cmd/controld/restore.go
  - control-plane/cmd/controld/main.go
  - control-plane/internal/config/masterkey.go
verified: 6e97d57
status: current
---

# Back up and restore the control plane

A control-plane backup is one passphrase-encrypted `.sqlbackup` archive of the data
directory: the SQLite database, the internal CA, the master key (when it is stored there)
and a manifest (`control-plane/internal/api/storage.go:BuildBackupArchive`). Backups can be
downloaded on demand (`POST /api/backup`, console action) or taken automatically into a
configured destination directory by the minute scheduler or a run-now request; both paths
build the same encrypted archive and restore the same way. This runbook covers scheduling,
taking that archive and restoring it. What the archive contains and how it is classified is
in [data classification](../../security/data-classification.md); the related settings are
in [configuration](../config.md); upgrade rollback is in
[deploy and rollback](../deploy-and-rollback.md).

## When to use it

- Before an upgrade or any change to the data directory that cannot be undone in the UI
  ([deploy and rollback](../deploy-and-rollback.md), "Keep a backup before upgrading").
- To let `controld` take encrypted backups automatically on a daily or weekly schedule and
  keep the newest copies (`retention_count`) in a destination directory.
- To recover a control plane after database corruption, a lost host, or a master-key change.
- To move a working control plane to another host or clone it into a test installation.

Do not use a restore to "resync" an agent: the archive carries the CA and the certificate
registry, and revocation lives in that database (`RevokeInstance`), so restoring an older
archive also restores its older revocation state.

## Prerequisites

- Admin access to the HTTP API. `POST /api/backup` has the `accessAdmin` policy
  (`control-plane/internal/api/handler.go:351`), so use the admin bearer token
  (`<data-dir>/admin.token` or `CONTROLD_ADMIN_TOKEN`, see [configuration](../config.md)) or
  an admin session.
- A passphrase of 12 to 1024 characters (`backup.MinPassphraseLen`, `MaxPassphraseLen`,
  `control-plane/internal/backup/crypt.go`).
- For scheduled or run-now backups: `CONTROLD_BACKUP_PASSPHRASE` in the `controld` service
  environment with that passphrase (12 to 1024 characters). It is read from the environment
  only and is never stored, returned by the API or logged; a missing or blank value blocks the
  run with `backup passphrase is not configured`.
- Free disk space: there is no in-memory size cap; the limits are disk space and the
  filesystem. The consistent snapshot and the plaintext ZIP are built in a private
  `backup-staging-*` directory inside the data directory (peak about the snapshot plus the
  ZIP), and the encrypted file is streamed to a temporary file (in that same staging
  directory for `POST /api/backup`, in the destination for scheduled or run-now backups).
  Encryption uses a fixed 1 MiB chunk buffer (`backup.ChunkSize`).
- For a restore: write access to the parent of the target data directory, the passphrase,
  and the master key when it is supplied through `CONTROLD_MASTER_KEY` instead of being
  stored in the data directory. The archive only contains `master.key` when the key exists
  there (`BuildBackupArchive`; `config.ReadMasterKeyFile`).

## Take the backup

Use the console's backup action or call the endpoint directly:

```sh
curl -sS -OJ -X POST "http://127.0.0.1:8080/api/backup" \
  -H "Authorization: Bearer $SQLAUDIT_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"passphrase": "correct horse battery staple"}'
```

- `POST` is the only accepted method; the body is `{"passphrase": "..."}` with unknown
  fields rejected and a 64 KiB body cap (`handleBackup`, `maxCreateBodyBytes`).
- The response is the archive itself: `Content-Type: application/octet-stream`,
  `Content-Disposition: attachment; filename="sqlaudit-backup-<UTC yyyyMMdd-HHmmss>.sqlbackup"`,
  `Cache-Control: no-store` (`control-plane/internal/api/storage.go:handleBackup`).
- The archive holds `controld.db` (a consistent SQLite snapshot), `ca.crt`, `ca.key.enc`,
  `master.key` when the key is kept in the data directory, and `manifest.json` with each
  file's size and SHA-256 (`BuildBackupArchive`).
- The snapshot and the ZIP are written on disk in a private `backup-staging-*` directory
  inside the data directory (directory `0700`, files `0600`), never to `%TEMP%`. The ZIP is
  built directly to `backup.zip` while each file's size and SHA-256 are streamed into the
  manifest; the snapshot is deleted as soon as the ZIP is complete. The encrypted response is
  streamed from a `0600` temp file in the same staging directory; the whole staging directory
  is removed after the response and on every error path (`BuildBackupArchive`,
  `writeBackupZip`, `handleBackup`). Stale staging directories older than one hour left by a
  crash are removed before each backup (`removeStaleBackupStaging`).
- The archive is encrypted with AES-256-GCM under an argon2id key (t=3, m=64 MiB, p=4) using
  the streaming format version 2 (`backup.EncryptFile`): the plaintext is split into fixed
  1 MiB chunks (`backup.ChunkSize`), each sealed with a unique nonce and AAD binding the
  header, chunk index and final flag; a final empty authenticated chunk closes the file, so
  truncation, reordering, replay, trailing bytes, corruption and a wrong passphrase all fail
  with `wrong passphrase or corrupted backup`. Every header byte is authenticated and header
  fields are bounds-checked before allocation (`control-plane/internal/backup/stream.go`).
  Legacy version 1 whole-file backups still decrypt (`backup.DecryptFile`); version 2 files
  cannot be read by `controld` 0.1.64 or older.

> Inferred: the passphrase is not stored anywhere, so a lost passphrase makes the archive
> unrecoverable.

The archive deliberately contains neither the admin token nor the server certificate:
`admin.token` is not added (`BuildBackupArchive`), and `server.crt`/`server.key` are reissued on
start when missing (`control-plane/internal/ca/servercerts.go:ensureServerCert`). After a
restore, `controld` generates a new `admin.token` when the file is absent
(`config.AdminToken`, see [configuration](../config.md)).

## Scheduled backups

Schedule and inspect automatic backups in the web console **Settings → Backups** or the
desktop console **Settings → Copia de seguridad** (Spanish title `COPIA DE SEGURIDAD`), or
through `GET`/`PUT /api/backup-schedule`, `GET /api/backups` and `POST /api/backups/run`
([HTTP API § Storage and backup](../../api/http.md#storage-and-backup)). All of these routes
are admin-only; a viewer gets 403 `{"error":"forbidden"}` and both consoles show the
admin-required hint. The configuration is stored in the `settings` table under
`backup.schedule`; the last run outcome is stored under `backup.state`
(`control-plane/internal/store/backup_schedule.go`).

- **Fields.** `enabled`; `cadence` (`daily` or `weekly`); `weekday` (`0`=Sunday ..
  `6`=Saturday, required for `weekly` and `null` for `daily`); `time_of_day` (`HH:MM`);
  `destination` (absolute path of an existing directory writable by the service account; a
  UNC share works when that account can write it); and `retention_count` (1 to 50, default 7).
  `PUT` replaces the schedule, except that omitting `retention_count` keeps the stored value.
  Times use the platform time zone (`GET/PUT /api/settings/timezone`, default
  `America/Tegucigalpa`).
- **Clock.** `controld` runs a backup scheduler every minute alongside the report scheduler
  (`control-plane/cmd/controld/backup_scheduler.go`). A due schedule runs once per local date
  after `time_of_day`; weekly runs only on `weekday`. It mirrors scheduled reports: a
  spring-forward gap runs once the local clock passes the scheduled time later that day, a
  repeated fall-back hour runs once, and a period missed while the service was down runs once
  on the next tick later that local date. A failed attempt records `last_run_at` and
  `last_status=error`, so the next attempt is the next period, not every minute. A tick that
  finds another backup running leaves the state unchanged and retries on the next minute.
- **Files.** Each successful run writes `sqlaudit-backup-YYYYMMDD-HHMMSS.sqlbackup` (UTC name;
  same encrypted archive format as `POST /api/backup`) to the destination through a temporary
  file with mode `0600`, fsync and rename. The ZIP is built in the data-directory staging
  directory and encrypted directly into the destination temp file (`.sqlaudit-backup-*.tmp`),
  removed on any failure (`writeBackupAtomic`); the same format version 2 applies and there
  is no in-memory size cap.
- **Retention.** After a successful write, only platform files matching
  `^sqlaudit-backup-\d{8}-\d{6}\.sqlbackup$` are pruned so the newest `retention_count` remain
  (name order is UTC creation order). Other files and folders in the destination are never
  touched. Retention is count-based only: there is no age-based policy and no automatic
  pruning of cold-archive or off-host copies.
- **Status.** `GET /api/backup-schedule` returns `passphrase_configured`, `timezone`,
  `last_run_at` (UTC RFC 3339), `last_status` (`ok` or `error`), `last_error` (up to 500
  characters) and `last_file` (kept from the last successful run on failure). `GET /api/backups`
  lists regular platform files newest first with `name`, `size_bytes` and `created_at` (file
  modification time, UTC RFC 3339). `POST /api/backups/run` runs a backup immediately and
  returns `{name, size_bytes, created_at}`; preflight errors (`backup destination is not
  configured`, `backup passphrase is not configured`) and `a backup is already running` leave
  the stored state unchanged, while a build or write failure records the error and answers 500
  `failed to create backup`.
- **Destination access.** The destination is operator-chosen and may be outside the data
  directory. On Linux the packaged unit runs with `ProtectSystem=strict` and only the data
  directory (and configured agent-bin path) in `ReadWritePaths`; a destination elsewhere needs
  a systemd drop-in adding it to `ReadWritePaths` and ownership for the service account. The
  save probe only checks that the directory exists and that `controld` can create a file in it
  at that moment.
- **Restore.** Scheduled files are the same encrypted format and restore with the command in
  [Restore](#restore) below; the passphrase is the one in `CONTROLD_BACKUP_PASSPHRASE` or the
  one passed with `--passphrase-file`.

## Verify the backup

- The download is a non-empty file with the `.sqlbackup` extension whose first 16 bytes are
  the magic `SQLAUDIT-BACKUP\x00` (`backup.IsEncryptedFile`, which reads only the prefix,
  `control-plane/internal/backup/stream.go`).
- The real check is an end-to-end restore into a scratch directory (the same command with
  an empty `--data-dir`): the manifest and each SHA-256 are verified before anything is
  written (`readBackupZip`, `verifyBackupManifest`,
  `control-plane/cmd/controld/restore.go`). A wrong passphrase or a modified entry fails
  there.

## Restore

```sh
controld restore-backup <file>.sqlbackup --data-dir <data-dir> --force \
  --passphrase-file <passphrase-file>
```

For a scheduled backup, pass the file path inside the destination directory and its
passphrase (`CONTROLD_BACKUP_PASSPHRASE` or `--passphrase-file`).

- `restore-backup` is a `controld` subcommand (`control-plane/cmd/controld/main.go`), implemented
  by `restoreBackupCommand` (`control-plane/cmd/controld/restore.go:restoreBackupCommand`).
- Passphrase resolution order: `--passphrase-file`, then `CONTROLD_BACKUP_PASSPHRASE`, then a
  no-echo prompt on a terminal; otherwise the command fails with `backup is encrypted:
  provide --passphrase-file, CONTROLD_BACKUP_PASSPHRASE, or run interactively`
  (`restore.go:backupPassphrase`). Trailing CR/LF in the file are trimmed.
- `--data-dir` defaults to `CONTROLD_DATA_DIR`, else `controld-data`
  (`restoreBackupCommand`) - not the service data directory, so pass it explicitly for a
  service installation.
- `--force` is required when `<data-dir>/controld.db` already exists: `data directory <dir>
  already contains controld.db; use --force to overwrite` (`restore.go:restoreEntries`).
- Passing `--passphrase-file` or `CONTROLD_BACKUP_PASSPHRASE` for an unencrypted legacy ZIP is
  an error (`this backup is not encrypted; do not pass a passphrase`); such a ZIP restores
  with the warning `warning: this backup is an unencrypted ZIP that contains the CA key and
  master.key; create new backups as encrypted .sqlbackup files` (`restoreBackupCommand`).
- Encrypted files are detected by their magic prefix without loading the whole file
  (`backup.IsEncryptedFile`). `restore-backup` streams the decryption (`backup.DecryptFile`,
  format version 1 or 2) into a private `0600` temp file in the system temp directory and
  removes it on return, including error paths; decryption and manifest verification finish
  before the target data directory is touched.
- Restoring very large archives still needs memory proportional to the extracted ZIP entries:
  after decryption the command reads each allow-listed entry into memory to verify its size
  and SHA-256 before staging (`readBackupZipReader`). The streaming change bounds backup
  creation memory, not restore memory.

What happens, in order (`control-plane/cmd/controld/restore.go:restoreEntries`):

1. An encrypted archive (version 1 or 2) is stream-decrypted into a temporary file removed on
   exit; a plain legacy `.zip` is read directly. The ZIP entries are read and the manifest is
   verified. Entries are limited to `controld.db`, `ca.crt`, `ca.key.enc`, optional
   `archive-signing.key.enc`, `master.key` and `manifest.json`, and traversal names are
   rejected (`validateBackupEntryName`).
2. A staging directory `.<data-dir-name>.restore-*` is created next to the data directory,
   mode 0700. Each entry is written 0600 and fsynced. `master.key` is validated and
   installed for this machine (DPAPI-protected on Windows, bound to the final data-directory
   path) instead of being copied raw (`installRestoredMasterKey`,
   `config.InstallMasterKeyAt`).
3. An existing data directory is renamed to `<data-dir>.pre-restore-<UTC yyyyMMdd-HHmmss>`,
   then the staging directory is renamed into place. On failure the staging directory is
   removed and the original directory is left untouched; if the final rename fails, the
   command tries to rename the old directory back.

```mermaid
sequenceDiagram
    autonumber
    actor O as Operator
    participant C as controld restore-backup
    participant P as Parent directory
    O->>C: restore-backup file --data-dir D --force
    C->>C: stream-detect/decrypt to temp (v1/v2 if encrypted), verify manifest and SHA-256
    C->>P: create .D.restore-*
    C->>P: write and fsync entries (master key protected)
    C->>P: rename D to D.pre-restore-<ts>
    C->>P: rename .D.restore-* to D
    C-->>O: backup restored to D
```

Afterwards start the service, or restart it if it is running. The command prints `previous
data directory moved to <path>` when it moved one, then `backup restored to <dir>` and
`next steps: 1. start the controld service, or restart it if it is already running`
(`restoreBackupCommand`).

> Inferred: stop `controld` before restoring. The command does not check for a running
> service, and it renames the whole data directory while the daemon may hold `controld.db`
> open. On Windows that can surface as `move existing data directory aside: ...`.

## Verify the restore

1. Start or restart the service and check it answers:
   `controld status` shows the service state and `HTTP <url>: up (HTTP 401)` or `200`
   (`control-plane/internal/svc/commands.go:Status`, see
   [deploy and rollback](../deploy-and-rollback.md)).
2. If the CA or master key does not match the database, `controld` refuses to start with
   `cannot decrypt CA key: wrong master key or corrupted key file`
   (`ca.ErrWrongMasterKey`, `control-plane/internal/ca/ca.go`). Restore the matching archive
   or supply the original `CONTROLD_MASTER_KEY`.
3. Log in and check that instances and their certificates are present: `GET
   /api/instances` and `GET /api/instances/{id}/certificates`
   (`control-plane/internal/api/factory.go:handleCertificates`).
4. Keep the archive, the passphrase and the `.pre-restore-*` directory until this check
   passes.

## Roll back or escape

- A failed restore leaves the data directory as it was; fix the cause (passphrase, archive,
  disk space, permissions) and retry.
- To undo a completed restore: stop the service, rename the restored directory aside, and
  rename `<data-dir>.pre-restore-<timestamp>` back to `<data-dir>`.

  > Inferred: this reverse rename is the rollback; no command performs it. The previous
  > directory is only renamed, never deleted (`restoreEntries`).

## Known failure modes

| Symptom | Cause | What to do |
|---|---|---|
| `wrong passphrase or corrupted backup` | GCM authentication failed: wrong passphrase, modified archive, truncation, trailing bytes or reordered/replayed v2 chunks (`backup.ErrWrongPassphrase`) | Use the original passphrase; if it is lost the archive cannot be recovered |
| `not an encrypted backup file`, `encrypted backup is truncated`, `invalid backup salt length`, `invalid backup kdf parameters` | File lacks the `.sqlbackup` magic or has a malformed/truncated header (`backup.DecryptFile`, `readV2Header`) | Use a complete backup created by `controld`, or the right file |
| `backup entry <name> sha256 mismatch`, `backup is missing <name> listed in manifest`, `backup entry <name> is not listed in manifest` | Archive modified or incomplete (`verifyBackupManifest`) | Take a new backup |
| `data directory <dir> already contains controld.db; use --force to overwrite` | Target is an existing installation (`restoreEntries`) | Add `--force`, or restore into an empty directory |
| `backup is encrypted: provide --passphrase-file, CONTROLD_BACKUP_PASSPHRASE, or run interactively` | No passphrase source (`backupPassphrase`) | Pass one of the three |
| `this backup is not encrypted; do not pass a passphrase` | Passphrase given for a legacy ZIP | Drop the passphrase |
| HTTP 500 `failed to create backup` | Disk staging (snapshot, ZIP, encrypted temp file), encryption or destination write failure during `POST /api/backup` or `POST /api/backups/run` (for example missing CA files, an unreadable master key, disk full or unwritable destination); the cause is logged | Read the `controld` log and fix the data directory or destination |
| HTTP 400 `backup destination is not configured` / `backup passphrase is not configured` | `POST /api/backups/run` before a destination is saved or with `CONTROLD_BACKUP_PASSPHRASE` missing/blank; a scheduled run records the failure in `last_error` and writes no file | Save the destination in the schedule or set the environment variable and restart `controld` |
| HTTP 409 `a backup is already running` | Another manual or scheduled backup is in progress in the same `controld` process | Wait for it to finish and retry |
| HTTP 400 `backup destination is not readable` | `GET /api/backups` cannot read the configured destination | Check that the directory exists and the service account can read it |
| HTTP 400 `destination must be an existing directory` / `destination directory is not writable` | `PUT /api/backup-schedule` destination is missing, is not a directory, or cannot be written by `controld` | Use an existing absolute directory writable by the service account (see Linux `ReadWritePaths` note above) |
| HTTP 400 `invalid backup schedule: ...` | `PUT /api/backup-schedule` failed validation (cadence, weekday, time, path or retention); the stored schedule is unchanged | Fix the named field |
| `scheduled backup failed` in the log / `last_status=error` | Scheduled run failed (missing passphrase or destination, build/encrypt/write error, disk full); the ticker continues | Read `last_error` and the `controld` log, fix the cause; the next period retries |
| `unsupported backup format version N` / `unsupported backup kdf N` | Archive written by a newer format (`backup.DecryptFile`); a version 2 archive needs `controld` 0.1.65 or newer (`unsupported backup format version 2` on 0.1.64 and older) | Use the matching `controld` version |
| `cannot decrypt CA key: wrong master key or corrupted key file` after a restore | Restored database and CA do not match the available master key (`ca.ErrWrongMasterKey`) | Restore the matching archive or set the original `CONTROLD_MASTER_KEY` |
| `move existing data directory aside: ...` | The target cannot be renamed, for example because a running service holds its files or permissions are missing (`restoreEntries`) | Stop the service, check permissions, retry |

The HTTP error catalogue for backups is also in [errors](../errors.md).

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- Should `restore-backup` refuse to run while the `controld` service is running instead of
  relying on the operator? `TBD (owner: control-plane maintainer)`.
- Retention is count-based only (`retention_count`): there is no age-based policy and off-host
  copies and cold-archive retention are outside the platform; who owns them?
  `TBD (owner: operations)`.
