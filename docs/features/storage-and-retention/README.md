---
title: Storage and retention
owner: TBD
sources:
  - control-plane/internal/store/**
  - control-plane/internal/backup/**
  - control-plane/internal/api/storage.go
  - control-plane/cmd/controld/*.go
  - control-plane/internal/config/config.go
verified: e66b5fc
status: current
---

# Storage and retention

Storage and retention owns the control plane's embedded SQLite database and the lifecycle around
it: schema migrations, the `settings` key/value table, storage statistics, scheduled pruning of
audit events, and encrypted backup and restore. It is also the layer every other feature stores
through, because `internal/store` is "the embedded (SQLite) storage layer. Only this package issues
SQL" (`control-plane/internal/store/doc.go:1`).

Use cases, one line each:

- Open the database at startup and apply pending migrations before serving.
- Prune audit events older than the retention window on a schedule.
- Report database size and contents, and change the retention window (`GET`/`PATCH /api/storage`).
- Create an encrypted `.sqlbackup` of the database, the CA and the master key (`POST /api/backup`).
- Restore such a backup into a data directory before starting the service (`controld restore-backup`).
- Persist small settings (retention, SMTP, LDAP) in one key/value table.

Who uses it:

- **Operators** see storage statistics, change `retention_days` and download backups from the
  console or the HTTP API ([HTTP API § Storage and backup](../../api/http.md#storage-and-backup)).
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
        api["HTTP API<br/>api/handler.go, api/storage.go"]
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
        settings["Settings<br/>settings.go, storage.go, ldap.go"]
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
| Settings | Key/value rows for retention (`storage.go`), SMTP (`settings.go`) and LDAP (`ldap.go`) | `control-plane/internal/store/storage.go:92`, `control-plane/internal/store/settings.go:11`, `control-plane/internal/store/ldap.go:12` |
| Storage operations | Statistics (event count, database/WAL bytes, oldest/newest event), batched deletes, `VACUUM INTO` snapshots and WAL checkpoint | `control-plane/internal/store/storage.go:24`, `:138`, `:174`, `:185` |
| Secret sealing | AES-256-GCM under the master key for stored passwords | `control-plane/internal/store/seal.go:30` `SealSecret` |
| Retention loop | First purges notification deliveries older than 30 days (fixed, independent of `retention_days`, also when `retention_days` is 0), then reads `retention_days`, deletes old events in batches, checkpoints and logs | `control-plane/cmd/controld/retention.go:15` `runRetentionOnce`, `:38` `runRetentionLoop` |
| Session purge loop | Deletes expired `auth_sessions` rows every 10 minutes (the session lifecycle belongs to access control) | `control-plane/cmd/controld/sessions.go:11`, `:14` |
| Storage API | `GET`/`PATCH /api/storage` and `POST /api/backup` | `control-plane/internal/api/storage.go:72` `handleStorage`, `:146` `handleBackup` |
| Backup crypto | `.sqlbackup` format: argon2id key derivation, then AES-256-GCM | `control-plane/internal/backup/crypt.go:101` `Encrypt`, `:133` `Decrypt` |
| Restore command | Validates a backup (allow-listed entries, manifest sizes and SHA-256) and restores it into a data directory | `control-plane/cmd/controld/restore.go:314` `restoreBackupCommand`, `:214` `restoreEntries` |

## External dependencies

| Dependency | Path / default | Used for | Source |
|---|---|---|---|
| SQLite database file | `--db-path` / `CONTROLD_DB_PATH`; `controld.db` for a foreground run, `<data-dir>/controld.db` for `controld service` | All persisted state | `control-plane/internal/config/config.go` `load`; [Deployment](../../architecture/deployment.md) |
| WAL side files | `<db-path>-wal` next to the database, plus the transient `-shm` shared-memory file while it is open | Write-ahead log in WAL mode | `control-plane/internal/store/store.go:60`; `control-plane/internal/store/storage.go:24` `StorageStats` |
| Data directory | `--data-dir` / `CONTROLD_DATA_DIR`; `controld-data` for a foreground run, the platform service directory for `controld service` | CA, certificates, master key, admin token; also holds the temporary backup staging directory | `control-plane/internal/config/config.go` `load`; `control-plane/internal/api/storage.go:324` `addSnapshot` |
| Backup destination | Not configured in code: `POST /api/backup` streams the archive to the HTTP client and the server keeps nothing | Off-host copies of `.sqlbackup` files | `control-plane/internal/api/storage.go:146` `handleBackup`; `TBD (owner: operations)` for where and how long they are kept |

The SQLite driver is `modernc.org/sqlite`, a pure Go, cgo-free implementation
(`control-plane/internal/store/store.go:12`). The database file itself is not encrypted; individual
secrets are sealed with the master key ([Data classification](../../security/data-classification.md)).

## Depends on / used by

- **Uses:** the SQLite driver, embedded migration files, the master key and data directory
  (`config.MasterKey`, `config.ReadMasterKeyFile`), and `golang.org/x/crypto/argon2` for backup
  encryption (`control-plane/internal/backup/crypt.go:29`).
- **Used by:** the ingest server, the HTTP API, the rules engine, the CA registry, session auth,
  the retention and session-purge loops, `controld issue-agent` and `controld restore-backup`.

## See also

[Data](data.md) · [Flows](flows.md) · [Deployment](../../architecture/deployment.md) ·
[Configuration](../../operations/config.md) · [Data classification](../../security/data-classification.md) ·
[HTTP API § Storage and backup](../../api/http.md#storage-and-backup)

There is no `states.md`: migrations are applied once and never rolled back (the runner has no down
path, `control-plane/internal/store/migrate.go`), and neither the settings rows nor a backup file
carry a stored lifecycle state.

## Open questions

- Who owns this feature document? `TBD (owner: project maintainer)`.
- Where off-host backups are stored and how long they are kept: `TBD (owner: operations)`; the same
  gap is open in [Data classification](../../security/data-classification.md#open-questions).
