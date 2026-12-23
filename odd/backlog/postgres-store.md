# Backlog: optional PostgreSQL store for controld
Status: BACKLOG — not scheduled. Keep SQLite (modernc.org/sqlite, cgo-free) as the default and only engine until a trigger below fires.
Origin: user spec "Soportar PostgreSQL opcional detrás de una interfaz Store en controld (manteniendo SQLite por defecto)", reviewed and deferred ("Eso de posgres no lo veamos ahora dejalo como backlog para un futuro pero bien especificado").

## When to schedule (triggers)
- 10+ SQL Server instances auditing DML, or sustained ingest > ~2k events/s, or SQLite file > ~50 GB with FTS5 + cold archive already in place; or
- a customer/compliance requirement for a server database, DBA-managed backups, or INSERT-only enforcement at the database role level.
Until then FTS5 search and the signed cold archive (odd/tasks/search-and-archive.md) are the scale answer.

## Goals
- G1 Abstract persistence behind segregated interfaces with a factory `Open(ctx, Config) (Store, error)`; SQLite behaviour unchanged (100% compatible, zero-friction install).
- G2 Optional PostgreSQL backend (`github.com/jackc/pgx/v5/pgxpool`, no cgo, no SQL shared with SQLite) for high concurrency, monthly partitioning of audit_events, instant retention by dropping partitions, and real immutability through role separation.
- G3 One contract test suite proving parity; always runs on SQLite; runs on PostgreSQL when `CONTROLD_TEST_POSTGRES_DSN` is set.

## Corrections to the original spec (must apply)
- C1 Naming convention: controld settings use the `CONTROLD_` prefix (docs/operations/config.md). Use `--db-driver`/`CONTROLD_DB_DRIVER` (default `sqlite`), `--db-dsn`/`CONTROLD_DB_DSN` (empty + sqlite = current default path), `--db-migrator-dsn`/`CONTROLD_DB_MIGRATOR_DSN` (optional, postgres only; defaults to DSN). Test DSN: `CONTROLD_TEST_POSTGRES_DSN`.
- C2 Full table inventory (the original list was outdated). As of migration 0022: instances, agents, audit_events (+ SQLite-only audit_events_fts), alarm_rules, alarm_incidents, incident_notes, rule_channels, notification_channels, notification_deliveries, exclusion_rules, auth_sessions, inventory_tables, inventory_columns, followed_tables, settings, agent_audit_health, agent_health_state, agent_spec_state, schema_migrations (+ any added later). Re-derive the list from the migrations when the work starts.
- C3 Event lookup without breaking the API: `/api/events/{id}` is used by web and desktop with the id only. Choose one: (a) keep `GetEvent(ctx, id)` and add a lookup index/table `event_ids(id → occurred_at)` in PostgreSQL, or (b) make new ids encode occurred_at (sortable, e.g. UUIDv7/ULID) and parse it for partition pruning while still accepting old ids. `GetEvent(ctx, id, occurredAt)` may exist internally but the HTTP contract stays id-only.
- C4 Idempotency key: SQLite enforces unique (instance_id, sequence_no). A partitioned table can only enforce uniqueness including occurred_at: PRIMARY KEY (occurred_at, instance_id, sequence_no). Document that dedup relies on agents resending the same occurred_at (true today: events are re-read from the audit file), and add a contract test for resend after restart.
- C5 Retention semantics: retention days are user-chosen (1–3650, 0 = keep) and days are archived before removal (signed cold archive). PostgreSQL drops whole monthly partitions only after every day in them is archived and older than the hot window; partial months older than the window are deleted by day (DELETE through the SECURITY DEFINER function) or kept until the month is fully expired — decide and document. The hard minimum in `drop_expired_audit_partitions` must not conflict with the user field: validate `retention_days` ≥ the PostgreSQL minimum (30) only when driver=postgres, with a clear API/UI error.
- C6 Search: SQLite uses FTS5 (token prefix, `q` and `statement_q`); PostgreSQL uses `pg_trgm` GIN (substring). The contract suite defines the common guarantee (whole-word matches found; punctuation queries fall back to substring) and marks engine-specific behaviour explicitly.
- C7 Backup/restore: SQLite uses VACUUM INTO + Argon2id/AES-GCM `.sqlbackup` and resets the FTS index after restore. PostgreSQL: the backup feature is disabled with a clear message ("use pg_dump / your DBA backup") or reimplemented as an encrypted logical export; decide in the ADR. Storage size/checkpoint APIs become engine-aware.
- C8 Immutability scope: INSERT-only for `sqlaudit_app` blocks the runtime role, not the schema owner or a superuser. Keep `prev_hash`/`event_hash` (nullable BYTEA) for the future hash chain (tamper-evident audit trail backlog item); do not claim tamper-proof storage from roles alone.
- C9 `make lint` currently fails on pre-existing issues (unformatted internal/auth/auth_test.go, desktop lints); fix or baseline them in a separate commit before requiring a clean lint for this work.

## Design (to implement when scheduled)
### Packages (control-plane/internal/store)
- `store.go`: segregated interfaces — EventStore, RetentionStore, InstanceStore, AgentStore, AlarmStore (rules, incidents, notes), NotificationStore (channels, rule_channels, deliveries), ExclusionStore, SessionStore, InventoryStore (tables, columns, followed), SettingsStore (incl. sealed secrets), HealthStore (audit health, health state, spec state), SearchIndex (engine capability), plus aggregate `Store` and `Open(ctx, Config)`.
- `models.go` (domain structs and filters), `errors.go` (ErrNotFound, ErrConflict, ErrInUse, …).
- `sqlite/`: current implementation moved here unchanged (WAL, `_txlock=immediate`, migrations, FTS5).
- `postgres/`: new implementation, own migrations.
- `storetest/contract.go`: reusable contract suite.
### RetentionStore
- `PrepareStorage(ctx, now)`: no-op on SQLite; PostgreSQL creates missing partitions for the current and next 2 months.
- `PruneBefore(ctx, cutoff)`: SQLite batched DELETE (existing); PostgreSQL per C5. Both run after the cold archive verified the affected days.
### PostgreSQL schema
- `audit_events PARTITION BY RANGE (occurred_at)`, partitions `audit_events_YYYY_MM`; PK (occurred_at, instance_id, sequence_no); `raw JSONB`; timestamps `TIMESTAMPTZ` UTC; `prev_hash BYTEA NULL`, `event_hash BYTEA NULL`.
- Indexes on the parent: (instance_id, occurred_at DESC); (instance_id, database_name, occurred_at DESC) WHERE database_name IS NOT NULL; (category, action, principal, occurred_at DESC); GIN pg_trgm on statement (and on the `q` columns as needed).
### Ingest
- `InsertBatch`: tx → `CREATE TEMP TABLE … ON COMMIT DROP` → `CopyFrom` → `INSERT INTO audit_events SELECT … ON CONFLICT (occurred_at, instance_id, sequence_no) DO NOTHING`.
### Roles
- `sqlaudit_migrator`: schema owner, migrations, partition management.
- `sqlaudit_app`: SELECT/INSERT/UPDATE/DELETE on operational tables (C2 list minus audit_events); only INSERT, SELECT on audit_events (no UPDATE/DELETE/TRUNCATE).
- `ALTER DEFAULT PRIVILEGES FOR ROLE sqlaudit_migrator IN SCHEMA public GRANT INSERT, SELECT ON TABLES TO sqlaudit_app;` plus explicit grants for operational tables created later (default privileges must not grant UPDATE/DELETE on future audit partitions).
- `drop_expired_audit_partitions(retention_days INT) RETURNS INT` — SECURITY DEFINER, `SET search_path = public, pg_temp`, rejects retention_days < 30; EXECUTE granted to sqlaudit_app, revoked from PUBLIC. A sibling function for per-day deletes if C5 chooses that path.
### controld
- Flags per C1; `PrepareStorage(ctx, time.Now().UTC())` at startup and in the retention loop; migrations run with the migrator DSN.

## Phases (each its own reviewed commits)
- P0 Prerequisites: current in-flight work merged (drift, multi-instance, FTS5, cold archive); C9 lint baseline.
- P1 Interfaces + `store/sqlite` move + `storetest` on SQLite only — no behaviour change; contract suite must pass on the existing code before any PostgreSQL code exists.
- P2 PostgreSQL: audit_events (partitions, COPY ingest, retention per C5, search per C6, event lookup per C3), roles and SECURITY DEFINER function, contract suite on PostgreSQL, role-permission test (sqlaudit_app UPDATE/DELETE on audit_events fails).
- P3 PostgreSQL: remaining tables (C2), settings sealed secrets, health/spec state, notification tables; backup decision (C7); engine-aware storage APIs.
- P4 Docs: new ADR complementing ADR-0004 (engine choice, engine-specific features, immutability scope C8), docs/operations/config.md, docs/features/storage-and-retention (both backends, partitioning, INSERT-only model), local test setup.

## Contract tests (minimum)
- InsertBatch normal + idempotent resend (same occurred_at, instance_id, sequence_no).
- QueryEvents filters: instance, database, category, action, principal, client_host, date range, `q`, `statement_q`, pagination and totals.
- GetEvent by id (C3).
- PrepareStorage and PruneBefore (with archive-verified days).
- Operational tables CRUD parity incl. sealed secrets and 409 in-use rules.
- PostgreSQL only: sqlaudit_app gets a permission error on UPDATE/DELETE/TRUNCATE of audit_events and on future partitions.

## Local PostgreSQL for the contract suite (reference)
`docker run --rm -d --name sqlaudit-pg -e POSTGRES_PASSWORD=dev -p 55432:5432 postgres:16` then run the bootstrap SQL for the two roles and `CONTROLD_TEST_POSTGRES_DSN=postgres://sqlaudit_app:…@localhost:55432/sqlaudit?sslmode=disable go test ./...` (exact bootstrap documented in P4).

## Risks
- Large refactor of ~15.5k lines in internal/store (~130 SQL call sites): reviewer load; mitigated by P1 being behaviour-neutral and split by interface.
- Engine drift: features built on SQLite specifics (FTS5, VACUUM INTO, `_txlock=immediate`) need PostgreSQL equivalents or explicit capability flags.
- New dependency (pgx) and an optional CI service for PostgreSQL.
