---
title: Storage and retention - flows
owner: TBD
sources:
  - control-plane/internal/store/store.go
  - control-plane/internal/store/migrate.go
  - control-plane/internal/store/storage.go
  - control-plane/cmd/controld/main.go
  - control-plane/cmd/controld/retention.go
  - control-plane/cmd/controld/restore.go
  - control-plane/internal/api/storage.go
  - control-plane/internal/api/backup_schedule.go
  - control-plane/internal/store/backup_schedule.go
  - control-plane/cmd/controld/backup_scheduler.go
  - control-plane/internal/backup/crypt.go
  - control-plane/internal/config/config.go
verified: 6e97d57
status: current
---

# Flows

Five critical flows: opening and migrating the database, pruning old audit events, creating an
encrypted backup (download and scheduled/run-now), and restoring one. Each diagram includes its
failure paths. HTTP details (status codes, exact error bodies) are in
[HTTP API § Storage and backup](../../api/http.md#storage-and-backup); the restore runbook is
[Backup and restore](../../operations/runbooks/backup-and-restore.md).

## Startup and migration

```mermaid
sequenceDiagram
    autonumber
    participant M as main
    participant C as config.Load
    participant O as store.Open
    participant G as migrate
    participant D as SQLite

    M->>C: parse flags and environment
    C-->>M: Config (DBPath, DataDir, RetentionDays, RetentionInterval, ...)
    alt configuration invalid
        C-->>M: validation error
        M->>M: log "invalid configuration"; exit 2
    else configuration valid
        M->>O: Open(cfg.DBPath)
        O->>D: sql.Open("sqlite", dsn with WAL, busy_timeout, synchronous, foreign_keys)
        alt driver or file open fails
            D-->>O: error
            O-->>M: open sqlite &lt;path&gt;: error
            M->>M: log "controld failed"; exit 1
        else handle created
            O->>G: migrate(ctx, db)
            G->>D: CREATE TABLE IF NOT EXISTS schema_migrations (...)
            G->>G: loadMigrations() (embedded files, sorted by version)
            loop every embedded migration
                G->>D: SELECT COUNT(*) FROM schema_migrations WHERE version = ?
                alt already recorded
                    D-->>G: count &gt; 0, skip
                else pending
                    G->>D: BEGIN
                    G->>D: execute NNNN_name.sql
                    alt migration SQL fails
                        G->>D: ROLLBACK
                        G-->>O: apply migration NNNN_name.sql: error
                        O->>D: Close
                        O-->>M: migrate &lt;path&gt;: error
                        M->>M: log "controld failed"; exit 1
                    else SQL succeeds
                        G->>D: INSERT INTO schema_migrations (version, name, applied_at)
                        G->>D: COMMIT
                    end
                end
            end
            G-->>O: nil
            O-->>M: *Store
            M->>M: continue startup (seed retention, serve)
        end
    end
```

- `Open` is the only constructor of a `Store`; it migrates before returning, so no repository or
  handler ever sees an unmigrated schema (`control-plane/internal/store/store.go:59-72`).
  `OpenExisting` refuses to create a missing database file and is used by
  `controld issue-agent` (`store.go:74`, `control-plane/cmd/controld/main.go:187`).
- Each migration commits separately (`migrate.go:77-94`), so a failed migration rolls back only
  itself: earlier migrations stay applied and recorded, and startup stops.
- There is no retry, no down migration and no automatic repair; the error is logged and the
  process exits (`control-plane/cmd/controld/main.go:94-103`).

## Retention pruning

With the cold archive enabled the job exports, verifies and then deletes whole UTC days instead; see [README § Cold archive](README.md#cold-archive). The sequence below is the behaviour with archiving disabled.

```mermaid
sequenceDiagram
    autonumber
    participant M as main
    participant R as runRetentionLoop
    participant S as store
    participant A as HTTP API
    actor Op as Operator

    M->>S: SeedRetentionDays(cfg.RetentionDays)
    Note over S: INSERT ... ON CONFLICT (key) DO NOTHING<br/>an existing value wins
    M->>R: go runRetentionLoop(ctx, st, cfg.RetentionInterval)
    R->>R: run() immediately, then on every ticker tick
    R->>S: RetentionDays()
    alt no retention_days row
        S-->>R: DefaultRetentionDays = 90
    else stored value
        S-->>R: stored days
    end
    alt days &lt;= 0
        R->>R: return, keep events forever
    else days &gt; 0
        R->>S: DeleteEventsBefore(now - days, 5000)
        loop until a batch deletes fewer than 5000 rows
            S->>S: BEGIN
            S->>S: DELETE FROM audit_events WHERE id IN (SELECT id ... occurred_at &lt; cutoff ORDER BY occurred_at LIMIT 5000)
            S->>S: COMMIT
        end
        alt a batch fails
            S-->>R: error (committed batches stay deleted)
            R->>R: log "retention job failed", continue with the next tick
        else all batches committed
            S-->>R: deleted total
            R->>S: Checkpoint() (PRAGMA wal_checkpoint(TRUNCATE))
            alt checkpoint fails
                S-->>R: error
                R->>R: log "retention job failed", continue with the next tick
            else
                R->>R: log "retention: deleted N events older than &lt;date&gt;" when N &gt; 0
            end
        end
    end
    Note over R: the loop waits for the next tick
    Op->>A: PATCH /api/storage {"retention_days": N}
    A->>S: SetRetentionDays(N)
    A-->>Op: {"retention_days": N}
    Note over R: the next run reads the new value
```

- The loop runs once at startup and then every `--retention-interval` /
  `CONTROLD_RETENTION_INTERVAL` (`control-plane/cmd/controld/retention.go:38-58`); the interval
  defaults to `1h` and configuration rejects non-positive values
  (`control-plane/internal/config/config.go:136-144`, `:196-197`).
- The window is the stored `retention_days` setting, not the flag: the flag only seeds a missing
  row (`control-plane/cmd/controld/main.go:234`,
  `control-plane/internal/store/storage.go:124-133`). `0` disables pruning.
- Deletion is batched at 5000 rows per transaction (`retention.go:13`), so a large backlog is
  removed in many small commits and a failure keeps everything already committed
  (`control-plane/internal/store/storage.go:138-170`). The cutoff is strict: events with
  `occurred_at` before `now - days` are deleted.
- After pruning, the WAL is checkpointed and truncated (`storage.go:185`). Every error is logged by
  the loop and does not stop the daemon (`retention.go:43-44`); a cancelled context is not logged.
- The retention window can be changed at runtime through `PATCH /api/storage`; the next run picks
  it up. Expired login sessions are pruned by a separate loop
  (`control-plane/cmd/controld/sessions.go:14`).

## Encrypted backup

```mermaid
sequenceDiagram
    autonumber
    actor Op as Administrator
    participant UI as Console or API client
    participant H as handleBackup
    participant B as BuildBackupArchive
    participant S as store
    participant P as backup.Encrypt
    participant FS as Filesystem

    Op->>UI: request a backup with a passphrase
    UI->>H: POST /api/backup {"passphrase": "..."}
    H->>H: validate passphrase length (12..1024 runes)
    alt too short or too long
        H-->>UI: 400 "passphrase must be at least 12 characters" or "passphrase must be at most 1024 characters"
    else valid
        H->>B: BuildBackupArchive(ctx)
        B->>S: StorageStats()
        alt db_bytes + wal_bytes &gt; 1 GiB
            B-->>H: errBackupTooLarge
            H-->>UI: 413 "database too large for an in-memory backup; stop the service and copy the data directory"
        else within the cap
            B->>FS: removeStaleBackupStaging(dataDir) (staging older than 1h)
            B->>FS: MkdirTemp(dataDir, "backup-staging-"), chmod 0700
            B->>S: SnapshotTo(stage/controld.db) (VACUUM INTO)
            alt snapshot or file read fails
                S-->>B: error
                B->>FS: RemoveAll(stage) (deferred)
                B-->>H: error
                H-->>UI: 500 "failed to create backup"
            else snapshot written
                B->>FS: add ca.crt, ca.key.enc, master.key (when present) and manifest.json to the ZIP
                alt a file is missing or the ZIP fails
                    B->>FS: RemoveAll(stage) (deferred)
                    B-->>H: error
                    H-->>UI: 500 "failed to create backup"
                else ZIP complete
                    B->>FS: RemoveAll(stage) (deferred)
                    B-->>H: ZIP bytes
                    H->>P: Encrypt(zip, passphrase)
                    alt encryption fails
                        P-->>H: error
                        H-->>UI: 500 "failed to create backup"
                    else
                        P-->>H: .sqlbackup bytes
                        H-->>UI: 200 application/octet-stream, attachment sqlaudit-backup-YYYYMMDD-HHMMSS.sqlbackup, Cache-Control no-store
                        UI->>Op: download; the operator stores it
                    end
                end
            end
        end
    end
```

- The endpoint is admin-only (`control-plane/internal/api/handler.go:213`). It holds the ZIP and
  the ciphertext in memory, hence the 1 GiB cap on database plus WAL
  (`control-plane/internal/api/storage.go:204-214`).
- The archive contains a consistent `VACUUM INTO` snapshot of the database, `ca.crt`,
  `ca.key.enc`, the raw `master.key` when one is stored (read through `config.ReadMasterKeyFile`,
  so the Windows DPAPI wrapper itself is never included), and a `manifest.json` with version,
  creation time and the size and SHA-256 of each listed file
  (`control-plane/internal/api/storage.go:290-376`, `BuildBackupArchive`, shared with scheduled
  and run-now backups). HTTP clients see the same list in
  [HTTP API § Storage and backup](../../api/http.md#storage-and-backup).
- The snapshot is staged in a `0700` directory named `backup-staging-*` inside the data directory
  (same location and ACL as `controld.db`) and removed on every path; leftovers older than one
  hour are removed on the next backup (`storage.go:264-288`, `:378-398`).
- Encryption is argon2id (t=3, m=64 MiB, p=4) followed by AES-256-GCM over the ZIP, with the header
  authenticated as additional data (`control-plane/internal/backup/crypt.go:1-15`, `:101-130`).
  The passphrase is never stored.
- For `POST /api/backup` the server keeps no copy of the archive: the backup destination is
  wherever the operator saves the download. Scheduled and run-now backups
  (`backup_schedule.go:RunBackup`) write the same encrypted archive into the configured
  destination directory atomically (temp file `0600` + rename) and prune older platform files
  there; the passphrase comes from `CONTROLD_BACKUP_PASSPHRASE`.

## Scheduled backup

```mermaid
sequenceDiagram
    autonumber
    participant T as minute ticker
    participant S as backupScheduler
    participant A as api.RunBackup
    participant D as Destination
    participant ST as settings

    T->>S: runBackupSchedulesOnce
    S->>ST: LoadBackupSchedule + backup.state
    S->>S: platform zone + backupScheduleDue
    alt not due
        S-->>T: nothing to do
    else due
        alt destination or passphrase missing
            S->>ST: save last_status=error, last_error
        else ready
            S->>A: RunBackup(dest, retention, CONTROLD_BACKUP_PASSPHRASE, now)
            alt another backup is running
                A-->>S: ErrBackupAlreadyRunning (state unchanged, retried next tick)
            else build, encrypt or write fails
                A->>ST: save last_status=error, last_error, keep last_file
            else success
                A->>D: write temp 0600, fsync, rename sqlaudit-backup-YYYYMMDD-HHMMSS.sqlbackup
                A->>D: prune older platform files to retention_count
                A->>ST: save last_status=ok, last_file, last_error=""
            end
        end
    end
```

- The scheduler loop starts with `controld` alongside the report scheduler
  (`control-plane/cmd/controld/main.go:run`, `cmd/controld/backup_scheduler.go:runBackupSchedulerLoop`)
  and ticks every minute; the first tick runs at startup.
- Due is decided by local wall-clock and local date in the platform time zone
  (`cmd/controld/backup_scheduler.go:backupScheduleDue`), same rules as scheduled reports: after
  `time_of_day` on the right weekday (weekly), once per local date, DST gap/repeat mirrored,
  missed period runs once later that local date. A failed attempt sets `last_run_at`, so the next
  attempt is the next period, not every minute.
- Scheduled and run-now backups share one process-wide lock (`api.RunBackup`); a tick that hits
  a manual run leaves state untouched and retries next minute.
- Failures are recorded in `backup.state` (`last_status=error`, `last_error` up to 500 runes,
  previous `last_file` kept) and logged; they never stop the ticker. The destination directory
  and the 1 GiB in-memory cap are the same limits as the download endpoint.

## Restore from backup

```mermaid
sequenceDiagram
    autonumber
    actor Op as Operator
    participant C as restore-backup
    participant FS as Filesystem
    participant D as backup.Decrypt
    participant Z as readBackupZipBytes
    participant R as restoreEntries

    Op->>C: controld restore-backup &lt;file&gt; --data-dir &lt;dir&gt; [--force] [--passphrase-file]
    C->>FS: os.ReadFile(backup)
    alt file starts with the SQLAUDIT-BACKUP magic
        C->>C: passphrase from --passphrase-file, CONTROLD_BACKUP_PASSPHRASE, or a terminal prompt
        alt no passphrase available
            C-->>Op: error "backup is encrypted: provide --passphrase-file, CONTROLD_BACKUP_PASSPHRASE, or run interactively"
        else passphrase available
            C->>D: Decrypt(raw, pass)
            alt wrong passphrase or modified file
                D-->>C: "wrong passphrase or corrupted backup"
                C-->>Op: error, nothing written
            end
        end
    else plain ZIP
        C->>C: warn "unencrypted ZIP contains the CA key and master.key"
        alt a passphrase was supplied
            C-->>Op: error "this backup is not encrypted; do not pass a passphrase"
        end
    end
    C->>Z: read ZIP entries
    Z->>Z: allow-list names, reject traversal, duplicates and symlinks, parse manifest, verify size and SHA-256
    alt invalid entry or manifest mismatch
        Z-->>C: error
        C-->>Op: error, nothing written
    else archive verified
        C->>R: restoreEntries(entries, dataDir, force)
        alt &lt;data-dir&gt;/controld.db exists and --force is not set
            R-->>C: error "... already contains controld.db; use --force to overwrite"
        else
            R->>FS: write entries to a 0700 staging directory next to dataDir, fsync
            R->>FS: install the restored master key (machine-protected where supported)
            R->>FS: rename existing dataDir to &lt;dataDir&gt;.pre-restore-&lt;timestamp&gt;
            alt renaming the staged copy into place fails
                R->>FS: rename the previous directory back
                R-->>C: error
            else
                R-->>C: moved-aside path
                C-->>Op: "previous data directory moved to ...", "backup restored to &lt;dir&gt;; next: start or restart the service"
            end
        end
    end
```

- Passphrase sources, in order: `--passphrase-file`, `CONTROLD_BACKUP_PASSPHRASE`, then a no-echo
  prompt when stdin is a terminal (`control-plane/cmd/controld/restore.go:382-403`).
- Only five entry names are accepted - `controld.db`, `ca.crt`, `ca.key.enc`, `master.key` and
  `manifest.json` - and path traversal, duplicates, symlinks and unlisted entries are rejected
  before anything is written (`restore.go:25-74`, `:110-192`).
- The restore is staged and renamed into place; on failure the staging directory is removed and
  the original data directory is left untouched (`restore.go:214-288`). An existing data directory
  is moved aside, never deleted, and its path is printed.
- The command does not open the restored database: migrations run when the service starts next
  (`control-plane/internal/store/store.go:59`).
- Scheduled backups restore with this same flow; pass the file inside the configured destination
  and the same passphrase (`CONTROLD_BACKUP_PASSPHRASE` or `--passphrase-file`).
