---
title: Runbook - back up and restore the control plane
owner: TBD
sources:
  - control-plane/internal/api/storage.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/backup/crypt.go
  - control-plane/cmd/controld/restore.go
  - control-plane/cmd/controld/main.go
  - control-plane/internal/config/masterkey.go
verified: da83a80
status: current
---

# Back up and restore the control plane

A control-plane backup is one passphrase-encrypted `.sqlbackup` archive of the data
directory: the SQLite database, the internal CA, the master key (when it is stored there)
and a manifest (`control-plane/internal/api/storage.go:buildBackup`). This runbook covers
taking that archive and restoring it. What the archive contains and how it is classified is
in [data classification](../../security/data-classification.md); the related settings are
in [configuration](../config.md); upgrade rollback is in
[deploy and rollback](../deploy-and-rollback.md).

## When to use it

- Before an upgrade or any change to the data directory that cannot be undone in the UI
  ([deploy and rollback](../deploy-and-rollback.md), "Keep a backup before upgrading").
- To recover a control plane after database corruption, a lost host, or a master-key change.
- To move a working control plane to another host or clone it into a test installation.

Do not use a restore to "resync" an agent: the archive carries the CA and the certificate
registry, and revocation lives in that database (`RevokeInstance`), so restoring an older
archive also restores its older revocation state.

## Prerequisites

- Admin access to the HTTP API. `POST /api/backup` has the `accessAdmin` policy
  (`control-plane/internal/api/handler.go:213`), so use the admin bearer token
  (`<data-dir>/admin.token` or `CONTROLD_ADMIN_TOKEN`, see [configuration](../config.md)) or
  an admin session.
- A passphrase of 12 to 1024 characters (`backup.MinPassphraseLen`, `MaxPassphraseLen`,
  `control-plane/internal/backup/crypt.go`).
- Free memory: the database snapshot, the ZIP and its ciphertext are all built in memory
  (`control-plane/internal/api/storage.go:defaultMaxBackupDBBytes` comment;
  `control-plane/internal/backup/crypt.go` package comment).
- For a restore: write access to the parent of the target data directory, the passphrase,
  and the master key when it is supplied through `CONTROLD_MASTER_KEY` instead of being
  stored in the data directory. The archive only contains `master.key` when the key exists
  there (`buildBackup`; `config.ReadMasterKeyFile`).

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
  file's size and SHA-256 (`buildBackup`).
- The snapshot is written into a `backup-staging-*` directory inside the data directory
  (mode 0700) and removed afterwards; stale staging directories older than one hour are
  removed on the next backup (`addSnapshot`, `removeStaleBackupStaging`).
- The archive is encrypted with AES-256-GCM under an argon2id key (t=3, m=64 MiB, p=4) and
  every header byte is authenticated (`control-plane/internal/backup/crypt.go`).

> Inferred: the passphrase is not stored anywhere, so a lost passphrase makes the archive
> unrecoverable.

The archive deliberately contains neither the admin token nor the server certificate:
`admin.token` is not added (`buildBackup`), and `server.crt`/`server.key` are reissued on
start when missing (`control-plane/internal/ca/servercerts.go:ensureServerCert`). After a
restore, `controld` generates a new `admin.token` when the file is absent
(`config.AdminToken`, see [configuration](../config.md)).

## Verify the backup

- The download is a non-empty file with the `.sqlbackup` extension whose first 16 bytes are
  the magic `SQLAUDIT-BACKUP\x00` (`backup.IsEncrypted`,
  `control-plane/internal/backup/crypt.go`).
- The real check is an end-to-end restore into a scratch directory (the same command with
  an empty `--data-dir`): the manifest and each SHA-256 are verified before anything is
  written (`readBackupZipBytes`, `verifyBackupManifest`,
  `control-plane/cmd/controld/restore.go`). A wrong passphrase or a modified entry fails
  there.

## Restore

```sh
controld restore-backup <file>.sqlbackup --data-dir <data-dir> --force \
  --passphrase-file <passphrase-file>
```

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
- Passing `--passphrase-file` or `CONTROLD_BACKPASSPHRASE` for an unencrypted legacy ZIP is
  an error (`this backup is not encrypted; do not pass a passphrase`); such a ZIP restores
  with the warning `warning: this backup is an unencrypted ZIP that contains the CA key and
  master.key; create new backups as encrypted .sqlbackup files` (`restoreBackupCommand`).

What happens, in order (`control-plane/cmd/controld/restore.go:restoreEntries`):

1. The archive is decrypted and its manifest verified. Entries are limited to
   `controld.db`, `ca.crt`, `ca.key.enc`, `master.key` and `manifest.json`, and traversal
   names are rejected (`validateBackupEntryName`).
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
    C->>C: decrypt, verify manifest and SHA-256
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
| `wrong passphrase or corrupted backup` | GCM authentication failed: wrong passphrase or modified archive (`backup.ErrWrongPassphrase`) | Use the original passphrase; if it is lost the archive cannot be recovered |
| `backup entry <name> sha256 mismatch`, `backup is missing <name> listed in manifest`, `backup entry <name> is not listed in manifest` | Archive modified or incomplete (`verifyBackupManifest`) | Take a new backup |
| `data directory <dir> already contains controld.db; use --force to overwrite` | Target is an existing installation (`restoreEntries`) | Add `--force`, or restore into an empty directory |
| `backup is encrypted: provide --passphrase-file, CONTROLD_BACKPASSPHRASE, or run interactively` | No passphrase source (`backupPassphrase`) | Pass one of the three |
| `this backup is not encrypted; do not pass a passphrase` | Passphrase given for a legacy ZIP | Drop the passphrase |
| HTTP 413 `database too large for an in-memory backup; stop the service and copy the data directory` | Database plus WAL over 1 GiB (`defaultMaxBackupDBBytes`) | Follow the message: stop the service and copy the data directory |
| HTTP 500 `failed to create backup` | Snapshot, ZIP or staging failure, for example missing CA files or an unreadable master key; the cause is logged (`handleBackup`) | Read the `controld` log and fix the data directory |
| `unsupported backup format version N` / `unsupported backup kdf N` | Archive written by a newer format (`backup.Decrypt`) | Use the matching `controld` version |
| `cannot decrypt CA key: wrong master key or corrupted key file` after a restore | Restored database and CA do not match the available master key (`ca.ErrWrongMasterKey`) | Restore the matching archive or set the original `CONTROLD_MASTER_KEY` |
| `move existing data directory aside: ...` | The target cannot be renamed, for example because a running service holds its files or permissions are missing (`restoreEntries`) | Stop the service, check permissions, retry |

The HTTP error catalogue for backups is also in [errors](../errors.md).

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- Should `restore-backup` refuse to run while the `controld` service is running instead of
  relying on the operator? `TBD (owner: control-plane maintainer)`.
- Scheduled backups and archive retention are not implemented; who owns them?
  `TBD (owner: operations)`.
