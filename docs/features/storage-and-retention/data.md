---
title: Storage and retention - data model
owner: TBD
sources:
  - control-plane/internal/store/migrations/**
  - control-plane/internal/store/store.go
  - control-plane/internal/store/migrate.go
  - control-plane/internal/store/storage.go
  - control-plane/internal/store/notification_deliveries.go
  - control-plane/internal/store/settings.go
  - control-plane/internal/store/ldap.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/backup_schedule.go
verified: 9f718a2
status: current
---

# Data model

This is the canonical overview of the control plane's single SQLite database: every table, how
they relate, and where each table's field dictionary lives. The schema is the sum of the embedded
migrations `0001`-`0020` plus the `schema_migrations` bookkeeping table created by the runner
(`control-plane/internal/store/migrate.go:51-55`). A table's field dictionary is owned by the
feature that owns the table; this document links to it instead of repeating it.

All timestamps are TEXT in the fixed-width UTC layout
`2006-01-02T15:04:05.000000000Z` so they sort chronologically (`timeLayout`,
`control-plane/internal/store/store.go:16`). The database runs in WAL mode with
`synchronous(NORMAL)`, `busy_timeout(15000)` and foreign keys enabled
(`control-plane/internal/store/store.go:60`).

## Tables and relations

The diagram shows each table's identity and relationship columns only; the dictionaries below and
in the owning feature documents describe the remaining fields.

```mermaid
erDiagram
    instances ||--o{ agents : "instance_id (FK)"
    instances ||--o{ exclusion_rules : "instance_id (FK, scope = instance)"
    alarm_rules ||--o{ alarm_incidents : "rule_id (FK)"
    alarm_rules ||--o{ rule_channels : "rule_id (FK, cascade)"
    notification_channels ||--o{ rule_channels : "channel_id (FK)"
    notification_channels ||--o{ notification_deliveries : "channel_id (FK, set null)"
    instances ||--o{ audit_events : "instance_id (logical, no FK)"
    instances ||--o{ issued_certificates : "identity (logical, no FK)"
    instances ||--o{ inventory_tables : "instance_id (logical, no FK)"
    inventory_tables ||--o{ inventory_columns : "table identity (logical, no FK)"
    instances ||--o{ followed_tables : "instance_id (logical, no FK)"

    instances {
        TEXT id PK
    }
    agents {
        TEXT id PK
        TEXT instance_id FK
    }
    audit_events {
        TEXT id PK
        TEXT instance_id
        BIGINT sequence_no
    }
    alarm_rules {
        TEXT id PK
    }
    alarm_incidents {
        TEXT id PK
        TEXT rule_id FK
    }
    exclusion_rules {
        TEXT id PK
        TEXT instance_id FK
    }
    settings {
        TEXT key PK
        TEXT value
    }
    auth_sessions {
        TEXT token_hash PK
        TEXT username
        TEXT expires_at
    }
    issued_certificates {
        TEXT serial PK
        TEXT identity
    }
    inventory_tables {
        TEXT instance_id PK
        TEXT database_name PK
        TEXT schema_name PK
        TEXT table_name PK
    }
    inventory_columns {
        TEXT instance_id PK
        TEXT database_name PK
        TEXT schema_name PK
        TEXT table_name PK
        TEXT column_name PK
    }
    followed_tables {
        TEXT instance_id PK
        TEXT database_name PK
        TEXT schema_name PK
        TEXT table_name PK
    }
    schema_migrations {
        INTEGER version PK
        TEXT name
        TEXT applied_at
    }
```

Only three foreign keys are declared: `agents.instance_id` and `exclusion_rules.instance_id` to
`instances(id)` (`control-plane/internal/store/migrations/0001_init.sql:15`,
`0004_exclusions.sql:8`) and `alarm_incidents.rule_id` to `alarm_rules(id)` (`0001_init.sql:65`).
`audit_events.instance_id` deliberately has no foreign key so ingest never fails or slows down on
high-volume writes (`0001_init.sql:25`). The other relationships drawn above are logical: the
columns hold the same identifier (`identity` is the instance id, as looked up in
`control-plane/internal/store/certificates.go:84`) but no constraint enforces them.

## Tables

Migration files live in `control-plane/internal/store/migrations/`. "Owner" is the feature whose
field dictionary describes the table; documents that do not exist yet are named in backticks.

| Table | Created / changed by | What it holds | Field dictionary owner |
|---|---|---|---|
| `instances` | `0001_init.sql:4`; columns added by `0002_instances_factory.sql:3-7`, `0003_instance_agent_config.sql:4-5`, `0009_certificates.sql:17-18`, `0010_legacy_revoked.sql:5` | One row per registered SQL Server instance: connection settings, provisioning metadata and revocation state | `docs/features/instances-and-certificates/data.md` (planned) |
| `agents` | `0001_init.sql:13` | One row per agent of an instance: version, certificate serial, status and last seen time | `docs/features/instances-and-certificates/data.md` (planned) |
| `audit_events` | `0001_init.sql:26`; `application_name` `0004_exclusions.sql:21`; `statement` `0013_event_statement.sql:4`; `recovered`, `source_key` `0046_event_recovery.sql` | The canonical audit events received from agents | [Audit log](../audit-log/data.md#audit_events) |
| `alarm_rules` | `0001_init.sql:50`; `silence_minutes` `0006_alarm_notifications.sql:4` | Alarm rule definitions, filters and notification targets | [Alarms](../alarms/data.md) |
| `alarm_incidents` | `0001_init.sql:63`; `notified_at` `0006_alarm_notifications.sql:5` | Incidents opened per rule and group, with their status and counts | [Alarms](../alarms/data.md) |
| `exclusion_rules` | `0004_exclusions.sql:5` | Noise-exclusion rules that agents apply before events leave SQL Server | [Audit log](../audit-log/data.md#exclusion_rules) |
| `settings` | `0007_storage.sql:3` | Key/value settings: retention, SMTP and LDAP | This document, [`settings`](#settings) |
| `notification_channels` | `0019_notification_channels.sql` | Named notification channels; the URL is sealed with the master key | [Notification channels](../notification-channels/README.md#storage) |
| `rule_channels` | `0020_notification_deliveries.sql` | Links alarm rules to their notification channels (`rule_id` cascades; `channel_id` has no cascade, so a used channel cannot be deleted) | [Notification channels](../notification-channels/README.md#routing) |
| `notification_deliveries` | `0020_notification_deliveries.sql` | Delivery history, 30-day retention; `channel_id` becomes NULL when the channel is deleted | [Notification channels](../notification-channels/README.md#delivery-history) |
| `auth_sessions` | `0008_auth_sessions.sql:4` | Directory-login sessions; only the SHA-256 of the bearer token is stored | `docs/features/access-control/data.md` (planned) |
| `issued_certificates` | `0009_certificates.sql:6` | Registry of every certificate issued by the internal CA, including revocation | `docs/features/instances-and-certificates/data.md` (planned) |
| `inventory_tables` | `0011_inventory.sql:3` | The latest table inventory snapshot per instance and database | `docs/features/inventory-tracking/data.md` (planned) |
| `inventory_columns` | `0011_inventory.sql:12` | Columns of those tables with their SQL Server sensitivity metadata | `docs/features/inventory-tracking/data.md` (planned) |
| `followed_tables` | `0012_followed_tables.sql:3` | Tables followed for audit, with their actions and label | `docs/features/inventory-tracking/data.md` (planned) |
| `schema_migrations` | Created by `migrate` (`control-plane/internal/store/migrate.go:51-55`) | Which embedded migrations have been applied | This document, [Schema migrations](#schema-migrations) |

## Schema migrations

`schema_migrations` is not created by a migration file: the runner creates it with
`CREATE TABLE IF NOT EXISTS` before reading the embedded set
(`control-plane/internal/store/migrate.go:51-55`). Migration files are named `NNNN_name.sql`,
parsed for their numeric prefix, and sorted by version (`migrate.go:24-48`).

| Column | Type | Meaning | Values |
|---|---|---|---|
| `version` | INTEGER PRIMARY KEY | Migration number from the file prefix | `1` to `13` in the current tree |
| `name` | TEXT NOT NULL | Migration file name | `NNNN_name.sql` |
| `applied_at` | TEXT NOT NULL | When it was applied, UTC | `timeLayout` text (`migrate.go:86-87`) |

A version is skipped when its row already exists (`SELECT COUNT(*) ... WHERE version = ?`,
`migrate.go:64-70`). Each migration runs in its own transaction: the SQL file is executed, the
`schema_migrations` row is inserted, and only then is the transaction committed
(`migrate.go:77-94`). There are no down migrations and no code path deletes a row, so the table
only grows and a migration is never re-applied.

## `settings`

The generic key/value table is shared infrastructure with no single feature owner: features
store their own namespace inside it. It is created empty; nothing is seeded in SQL
(`0007_storage.sql:1-2`).

| Field | Type | Meaning | Valid values | Written by |
|---|---|---|---|---|
| `settings.key` | TEXT PRIMARY KEY | Setting name, namespaced by prefix | `retention_days`, `smtp.*`, `smtp_seeded`, `ldap.*`, `backup.*` (see below) | The per-feature writers |
| `settings.value` | TEXT NOT NULL | Setting value rendered as text | Depends on the key; booleans are `1`/`0`, encrypted secrets are base64 | The per-feature writers |

| Key family | Owner | Meaning |
|---|---|---|
| `retention_days` | This feature | Hot days (**días en caliente**) of audit events kept in SQLite: integer `0`-`3650`, default `90`; `0` keeps them forever |
| `archive.enabled`, `archive.destination` | This feature | Cold archive switch (`1`/`0`) and destination folder (local absolute path or UNC share) |
| `backup.schedule`, `backup.state` | This feature | Scheduled backup configuration (JSON: `enabled`, `cadence`, `weekday`, `time_of_day`, `destination`, `retention_count`) and last run outcome (JSON: `last_run_at`, `last_status`, `last_error`, `last_file`). The passphrase is never stored; it comes from `CONTROLD_BACKUP_PASSPHRASE` (`control-plane/internal/store/backup_schedule.go`) |
| `smtp.host`, `smtp.port`, `smtp.user`, `smtp.password_enc`, `smtp.from`, `smtp.tls`, `smtp_seeded` | [Alarms](../alarms/data.md#smtp-settings) | SMTP delivery settings; the password is sealed with the master key |
| `ldap.*` (`ldap.enabled` through `ldap.session_hours`) | `docs/features/access-control/data.md` (planned) | Directory-login settings; the bind password is sealed with the master key (`control-plane/internal/store/ldap.go:12-23`) |
| `health.notify_channel`, `health.notify_target` | [Agents](../agents/README.md) | Legacy health notification target: read once by the channel migration, then ignored (kept for one version) |
| `health.channel_ids` | [Notification channels](../notification-channels/README.md#routing) | JSON array of the channel ids audit health changes are sent to |
| `notify.channels_migrated` | [Notification channels](../notification-channels/README.md#migration-of-legacy-targets) | `1` once the legacy targets became channels |
| `rules.coverage_prune_cursor`, `rules.coverage_watermark` | [Alarms](../alarms/data.md#alarm_incident_events) | Covered-event cleanup cursor and monotonic evaluation watermark (RFC 3339 UTC) persisted across restarts |

### `retention_days`

- Read by `RetentionDays` (`control-plane/internal/store/storage.go:92`): a missing row returns
  `DefaultRetentionDays` = `90` (`storage.go:15`), a non-numeric value fails with
  `parse retention_days`, and a negative value fails with `stored retention_days must be
  non-negative`.
- Written by `SetRetentionDays` (`storage.go:112`), which rejects negative values and values above `MaxRetentionDays` = `3650`, and seeded once
  by `SeedRetentionDays` (`storage.go:124`) with `INSERT ... ON CONFLICT (key) DO NOTHING`.
- The daemon seeds it from `--retention-days` / `CONTROLD_RETENTION_DAYS` at startup
  (`control-plane/cmd/controld/main.go:234`). Because seeding never overwrites, a value stored
  earlier - including one changed through `PATCH /api/storage` - wins over the flag
  (`storage.go:129`).

## Indexes

Constraints are enforced by SQLite itself; this table lists only the explicitly named indexes
other than those on `audit_events`.

| Index | Definition | Table | Migration |
|---|---|---|---|
| `idx_agents_instance_id` | `(instance_id)` | `agents` | `0001_init.sql:23` |
| `idx_alarm_incidents_rule_id` | `(rule_id)` | `alarm_incidents` | `0001_init.sql:74` |
| `idx_alarm_incidents_rule_lower_group` | `(rule_id, lower(group_key), opened_at, id)` | `alarm_incidents` | `0044_alarm_incident_spelling_index.sql` |
| `idx_exclusion_rules_instance_id` | `(instance_id)` | `exclusion_rules` | `0004_exclusions.sql:18` |
| `idx_auth_sessions_expires` | `(expires_at)` | `auth_sessions` | `0008_auth_sessions.sql:13` |
| `idx_issued_certificates_identity` | `(identity, issued_at)` | `issued_certificates` | `0009_certificates.sql:16` |
| `idx_rule_channels_channel` | `(channel_id)` | `rule_channels` | `0020_notification_deliveries.sql` |
| `idx_notification_deliveries_created` | `(created_at)` | `notification_deliveries` | `0020_notification_deliveries.sql` |
| `idx_notification_deliveries_channel` | `(channel_id, created_at)` | `notification_deliveries` | `0020_notification_deliveries.sql` |
| `idx_notification_deliveries_status` | `(status, created_at)` | `notification_deliveries` | `0020_notification_deliveries.sql` |

Before migration 0046, `audit_events` had seven explicit indexes (dedup, instance,
category/action, time ordering, failed-event partial index and category/time), documented
in [Audit log § Keys and indexes](../audit-log/data.md#keys-and-indexes).

Migration `0046_event_recovery.sql` (additive) adds `audit_events.recovered` (`INTEGER NOT
NULL DEFAULT 0`; `1` for rows inserted by the safe recovery pass) and
`audit_events.source_key` (`TEXT`; canonical source identity, backfilled for every existing
row). The backfill uses the position key
`p:<lowercase hex UTF-8 file_name>:<offset>:<sequence_number>` when `raw` carries a valid
position (`file_name` non-empty; `audit_file_offset` and `sequence_number` JSON integers or
digit-only strings of 1..18 digits, normalized without leading zeros); otherwise it uses
the content key `c:<token>|...` over the stable stored columns (`occurred_at`,
`instance_id`, `database_name`, `engine`, `category`, `action`, `principal`,
`client_host`, `object_name`, `success`, `severity`, `session_id`, `application_name`,
`statement`; NULL is `n`, text is `x` plus lowercase hex UTF-8, success is `0`/`1`). The
Go builder in `control-plane/internal/store/event_source_key.go` matches this SQL. The
migration also adds `idx_audit_events_instance_source_key` on `(instance_id, source_key)`
for per-instance recovered-event multiset dedup.

## Physical layout

- The database is one file plus `-wal` and `-shm` side files. `StorageStats` finds the main file
  through `PRAGMA database_list` and stats it and `<path>-wal`
  (`control-plane/internal/store/storage.go:24-88`).
- `Close` and the retention job both truncate the WAL with
  `PRAGMA wal_checkpoint(TRUNCATE)` (`control-plane/internal/store/store.go:82`,
  `storage.go:185`).
- The file is not encrypted as a whole; secrets in it are sealed individually with the master key
  ([Data classification](../../security/data-classification.md)).
- Backup creation writes the plaintext snapshot and ZIP only into a private
  `backup-staging-*` directory in the data directory (`0700`, files `0600`), never in the
  database file or system temp; the staging directory is removed after use and on failures.
  Scheduled backups encrypt directly into a `0600` temp file in the destination, and
  `restore-backup` writes a decrypted temp ZIP (`sqlaudit-restore-*.zip`, `0600`) in the
  system temp directory that is removed on exit. No backup staging state is stored in SQLite
  beyond `backup.schedule`/`backup.state` in `settings`.

## `archived_days`

Migration `0023_archived_days.sql` (additive). One row per UTC day exported by the cold archive ([README § Cold archive](README.md#cold-archive)).

| Column | Type | Meaning |
|---|---|---|
| `day` | TEXT PRIMARY KEY | UTC day `YYYY-MM-DD` |
| `row_count` | INTEGER | Events exported |
| `bytes` | INTEGER | Size of the `.jsonl.gz` |
| `sha256` | TEXT | SHA-256 of the `.jsonl.gz` (also in the manifest) |
| `path` | TEXT | Full path of the `.jsonl.gz` |
| `max_rowid` | INTEGER | Highest `audit_events` rowid included; later rows of the same day are never deleted without being archived |
| `verified_at` | TEXT | Verification time, `timeLayout` UTC; empty when never verified |
| `status` | TEXT | `verified` (written and re-read, rows not yet removed), `archived` (rows removed), `failed` |
| `reason` | TEXT | Failure cause, at most 500 bytes; empty unless `failed` |

## `archived_segments`

Migration `0024_archived_segments.sql`. Same columns and statuses as `archived_days`, keyed by `(day, seq)` with `seq` >= 1: one row per supplemental late segment (`<day>.late-<seq>.jsonl.gz`) of a day that was already archived.

## Retention

Only `audit_events` is pruned by this feature's retention job (`DeleteEventsBefore`,
`control-plane/internal/store/storage.go:138`). `auth_sessions` is purged separately every 10
minutes by `runSessionPurgeLoop` using `expires_at`
(`control-plane/cmd/controld/sessions.go:11`); alarm incidents and rules are kept until deleted by
the operator ([Alarms](../alarms/data.md)). Settings rows are kept until their feature replaces or
clears them, and `schema_migrations` is never pruned. The pruning sequence is in
[Flows](flows.md#retention-pruning).

## Open questions

- Who owns this document? `TBD (owner: project maintainer)`.
- The `0001_init.sql` header says the schema is "Portable across SQLite and PostgreSQL"
  (`0001_init.sql:1`), but only the SQLite driver is wired
  (`control-plane/internal/store/store.go:12`). Whether a PostgreSQL backend is still planned:
  `TBD (owner: architecture)`.
